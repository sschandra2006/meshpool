# MeshPool + NexusOS Personal-Voice QLoRA + DiLoCo Trainer

Tuned specifically for **RTX 3050 Laptop (`4 GB` VRAM)** — see `F:\NexusOS\personal plan.md` for full rationale.

## Quick Validate (No GPU / No Downloads Needed)
```powershell
python scripts/train-nexus-lora/train_qlora_diloco.py --preset 1.5b --dataset scripts/train-nexus-lora/style_examples.sample.jsonl --dry-run
```

## Real Overnight Run (AC Power + Cooling Pad + `<= 80 °C`)
```powershell
pip install torch transformers peft bitsandbytes accelerate
python scripts/train-nexus-lora/train_qlora_diloco.py --preset 3b --dataset F:\NexusOS\personal\training\style_examples.jsonl --output-dir .\nexus_lora_3b --epochs 2
```
Merge into base weights, convert to `Q4_K_M` `.gguf` with `llama.cpp`'s `convert_hf_to_gguf.py`, and point NexusOS to MeshPool (`http://localhost:8080/v1`).
