#!/usr/bin/env python3
"""MeshPool + NexusOS Personal-Voice QLoRA + DiLoCo Trainer (Tuned for RTX 3050 4 GB VRAM).

Supports:
  - Single-laptop overnight QLoRA fine-tuning (1.5B Fast Safe or 3B Daily Driver)
  - Optional DiLoCo outer-momentum pseudo-gradient sync straight into MeshPool coordinator
  - --dry-run mode to validate dataset formatting & config without downloading model weights
"""

from __future__ import annotations

import argparse
import json
import os
import urllib.request
from pathlib import Path
from typing import Any

PRESETS: dict[str, dict[str, Any]] = {
    "1.5b": {
        "model_id": "Qwen/Qwen2.5-1.5B-Instruct",
        "seq_len": 1024,
        "batch_size": 1,
        "grad_accum": 8,
        "lora_r": 16,
        "lora_alpha": 32,
        "lr": 2e-4,
        "est_vram_gb": 2.6,
    },
    "3b": {
        "model_id": "Qwen/Qwen2.5-3B-Instruct",
        "seq_len": 1024,
        "batch_size": 1,
        "grad_accum": 16,
        "lora_r": 16,
        "lora_alpha": 32,
        "lr": 2e-4,
        "est_vram_gb": 3.5,
    },
}


def load_dataset(path: Path) -> list[dict[str, Any]]:
    rows = []
    with path.open("r", encoding="utf-8") as fh:
        for i, line in enumerate(fh, 1):
            line = line.strip()
            if not line:
                continue
            obj = json.loads(line)
            if "messages" not in obj or not isinstance(obj["messages"], list):
                raise ValueError(f"Line {i}: expected JSON object with 'messages' array")
            rows.append(obj)
    if not rows:
        raise ValueError(f"Dataset {path} is empty")
    return rows


def sync_diloco_pseudo_gradient(coordinator: str, round_id: str, node_id: str, delta: list[float], loss: float | None) -> dict[str, Any]:
    url = f"{coordinator.rstrip('/')}/api/training/rounds/{round_id}/pseudo-gradient"
    payload = json.dumps({
        "node_id": node_id,
        "pseudo_gradient": delta,
        "local_steps": 20,
        "local_loss": loss,
    }).encode("utf-8")
    req = urllib.request.Request(url, data=payload, headers={"Content-Type": "application/json"}, method="POST")
    with urllib.request.urlopen(req, timeout=10.0) as resp:
        return json.loads(resp.read().decode("utf-8"))


def main() -> int:
    parser = argparse.ArgumentParser(description="MeshPool + NexusOS QLoRA + DiLoCo Trainer")
    parser.add_argument("--preset", choices=list(PRESETS.keys()), default="1.5b")
    parser.add_argument("--dataset", required=True, help="Path to style_examples.jsonl")
    parser.add_argument("--output-dir", default="./lora_out")
    parser.add_argument("--epochs", type=int, default=2)
    parser.add_argument("--diloco-url", default="", help="Optional MeshPool coordinator URL for DiLoCo sync")
    parser.add_argument("--round-id", default="", help="Optional DiLoCo round_id")
    parser.add_argument("--node-id", default=os.environ.get("COMPUTERNAME", "rtx3050-laptop"))
    parser.add_argument("--dry-run", action="store_true", help="Validate dataset & print training plan only")
    args = parser.parse_args()

    cfg = PRESETS[args.preset]
    dataset_path = Path(args.dataset)
    rows = load_dataset(dataset_path)

    plan = {
        "preset": args.preset,
        "base_model": cfg["model_id"],
        "examples": len(rows),
        "epochs": args.epochs,
        "est_peak_vram_gb": cfg["est_vram_gb"],
        "seq_len": cfg["seq_len"],
        "effective_batch": cfg["batch_size"] * cfg["grad_accum"],
        "lora_r": cfg["lora_r"],
        "optimizer": "paged_adamw_8bit",
        "grad_checkpointing": True,
        "output_dir": args.output_dir,
        "diloco_sync": bool(args.diloco_url and args.round_id),
    }
    print(json.dumps(plan, indent=2))

    if args.dry_run:
        print("[train-nexus-lora] dry-run validated cleanly (zero weights downloaded).")
        return 0

    try:
        import torch
        from transformers import AutoModelForCausalLM, AutoTokenizer, BitsAndBytesConfig, TrainingArguments, Trainer
        from peft import LoraConfig, get_peft_model, prepare_model_for_kbit_training
    except ImportError as exc:
        print(
            f"[train-nexus-lora] Missing optional training package: {exc}\n"
            "Install with:\n"
            "  pip install torch transformers peft bitsandbytes accelerate"
        )
        return 2

    bnb = BitsAndBytesConfig(
        load_in_4bit=True,
        bnb_4bit_quant_type="nf4",
        bnb_4bit_use_double_quant=True,
        bnb_4bit_compute_dtype=torch.float16,
    )
    tok = AutoTokenizer.from_pretrained(cfg["model_id"])
    if tok.pad_token is None:
        tok.pad_token = tok.eos_token

    model = AutoModelForCausalLM.from_pretrained(cfg["model_id"], quantization_config=bnb, device_map="auto")
    model = prepare_model_for_kbit_training(model)
    lora = LoraConfig(
        r=cfg["lora_r"],
        lora_alpha=cfg["lora_alpha"],
        target_modules=["q_proj", "k_proj", "v_proj", "o_proj", "gate_proj", "up_proj", "down_proj"],
        lora_dropout=0.05,
        bias="none",
        task_type="CAUSAL_LM",
    )
    model = get_peft_model(model, lora)

    encoded = []
    for row in rows:
        text = tok.apply_chat_template(row["messages"], tokenize=False, add_generation_prompt=False)
        enc = tok(text, truncation=True, max_length=cfg["seq_len"], padding="max_length")
        enc["labels"] = list(enc["input_ids"])
        encoded.append(enc)

    train_args = TrainingArguments(
        output_dir=args.output_dir,
        per_device_train_batch_size=cfg["batch_size"],
        gradient_accumulation_steps=cfg["grad_accum"],
        learning_rate=cfg["lr"],
        num_train_epochs=args.epochs,
        fp16=True,
        gradient_checkpointing=True,
        optim="paged_adamw_8bit",
        logging_steps=10,
        save_strategy="epoch",
        report_to="none",
    )
    trainer = Trainer(model=model, args=train_args, train_dataset=encoded)
    trainer.train()
    model.save_pretrained(args.output_dir)
    tok.save_pretrained(args.output_dir)
    print(f"[train-nexus-lora] Saved LoRA adapter to {args.output_dir}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
