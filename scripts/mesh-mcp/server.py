#!/usr/bin/env python3
"""Zero-dependency MCP (Model Context Protocol) stdio JSON-RPC 2.0 server for MeshPool.

Lets NexusOS, Cursor, Claude Desktop, or Antigravity inspect pool status,
recommend models, submit jobs, create pairing codes, hedge stragglers, and
pause/resume MeshPool safely via typed MCP tools.

Usage:
  python scripts/mesh-mcp/server.py
Env:
  MESHPOOL_COORDINATOR (default: http://127.0.0.1:9000)
  MESHPOOL_AGENT       (default: http://127.0.0.1:8080)
  MESHPOOL_POOL_ID     (default: local-pool)
"""

from __future__ import annotations

import json
import os
import sys
import urllib.error
import urllib.request
from typing import Any

COORD = os.environ.get("MESHPOOL_COORDINATOR", "http://127.0.0.1:9000").rstrip("/")
AGENT = os.environ.get("MESHPOOL_AGENT", "http://127.0.0.1:8080").rstrip("/")
POOL = os.environ.get("MESHPOOL_POOL_ID", "local-pool")

TOOLS: list[dict[str, Any]] = [
    {
        "name": "meshpool_status",
        "description": "Get coordinator health, local agent status, battery/AC state, and active frontier model recommendation.",
        "inputSchema": {"type": "object", "properties": {}},
    },
    {
        "name": "meshpool_list_nodes",
        "description": "List all registered devices (laptops, PCs, lab PCs, phones, tablets, browsers) in the pool.",
        "inputSchema": {
            "type": "object",
            "properties": {"pool_id": {"type": "string"}},
        },
    },
    {
        "name": "meshpool_layer_plan",
        "description": "Compute zone-aware Halda-style LLM layer assignments across online pool devices.",
        "inputSchema": {
            "type": "object",
            "properties": {"pool_id": {"type": "string"}, "total_layers": {"type": "integer"}},
        },
    },
    {
        "name": "meshpool_create_invite",
        "description": "Generate a one-time pairing code (MESH-XXXX-YYYY) for another PC or phone to join.",
        "inputSchema": {
            "type": "object",
            "properties": {"pool_id": {"type": "string"}, "role": {"type": "string"}},
        },
    },
    {
        "name": "meshpool_submit_job",
        "description": "Submit a safe typed job (blender, ffmpeg, wasm) to the pool.",
        "inputSchema": {
            "type": "object",
            "required": ["title", "runner"],
            "properties": {
                "pool_id": {"type": "string"},
                "title": {"type": "string"},
                "runner": {"type": "string", "enum": ["blender", "ffmpeg", "wasm"]},
                "params": {"type": "object"},
            },
        },
    },
    {
        "name": "meshpool_pause_resume",
        "description": "Pause or resume the pool (Owner / Lab Admin control).",
        "inputSchema": {
            "type": "object",
            "required": ["paused"],
            "properties": {"pool_id": {"type": "string"}, "paused": {"type": "boolean"}},
        },
    },
    {
        "name": "meshpool_hedge_stragglers",
        "description": "Trigger speculative hedging for active tasks running >2x median peer duration.",
        "inputSchema": {
            "type": "object",
            "properties": {"pool_id": {"type": "string"}},
        },
    },
]


def http_json(method: str, url: str, body: dict[str, Any] | None = None) -> Any:
    data = json.dumps(body).encode("utf-8") if body is not None else None
    headers = {"Content-Type": "application/json"} if data is not None else {}
    req = urllib.request.Request(url, data=data, headers=headers, method=method)
    with urllib.request.urlopen(req, timeout=5.0) as resp:
        return json.loads(resp.read().decode("utf-8"))


def call_tool(name: str, args: dict[str, Any]) -> Any:
    pid = args.get("pool_id") or POOL
    if name == "meshpool_status":
        out: dict[str, Any] = {}
        try:
            out["coordinator"] = http_json("GET", f"{COORD}/health")
        except Exception as exc:
            out["coordinator"] = {"error": str(exc)}
        try:
            out["agent"] = http_json("GET", f"{AGENT}/local/status")
        except Exception as exc:
            out["agent"] = {"error": str(exc)}
        return out
    if name == "meshpool_list_nodes":
        return http_json("GET", f"{COORD}/api/pools/{pid}/nodes")
    if name == "meshpool_layer_plan":
        layers = int(args.get("total_layers", 40))
        return http_json("GET", f"{COORD}/api/pools/{pid}/layer-plan?total_layers={layers}")
    if name == "meshpool_create_invite":
        return http_json("POST", f"{COORD}/api/pools/{pid}/invites", {
            "ttl_minutes": 1440,
            "default_role": args.get("role", "friend"),
            "max_uses": 25,
        })
    if name == "meshpool_submit_job":
        return http_json("POST", f"{COORD}/api/jobs", {
            "title": args["title"],
            "owner_id": "mcp-owner",
            "pool_id": pid,
            "runner": args["runner"],
            "params": args.get("params", {"dry_run": True}),
        })
    if name == "meshpool_pause_resume":
        return http_json("POST", f"{COORD}/api/pools/{pid}/pause", {
            "paused": bool(args["paused"]),
            "actor_node_id": "mcp-owner",
        })
    if name == "meshpool_hedge_stragglers":
        return http_json("POST", f"{COORD}/api/pools/{pid}/hedge-stragglers", {})
    raise ValueError(f"Unknown tool: {name}")


def handle_request(msg: dict[str, Any]) -> dict[str, Any] | None:
    req_id = msg.get("id")
    method = msg.get("method", "")
    params = msg.get("params") or {}

    if method == "initialize":
        return {
            "jsonrpc": "2.0",
            "id": req_id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "meshpool-mcp", "version": "0.1.0"},
            },
        }
    if method == "notifications/initialized":
        return None
    if method == "tools/list":
        return {"jsonrpc": "2.0", "id": req_id, "result": {"tools": TOOLS}}
    if method == "tools/call":
        tname = params.get("name", "")
        targs = params.get("arguments") or {}
        try:
            res = call_tool(tname, targs)
            return {
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "content": [{"type": "text", "text": json.dumps(res, indent=2)}],
                    "isError": False,
                },
            }
        except Exception as exc:
            return {
                "jsonrpc": "2.0",
                "id": req_id,
                "result": {
                    "content": [{"type": "text", "text": f"Error: {exc}"}],
                    "isError": True,
                },
            }
    return {
        "jsonrpc": "2.0",
        "id": req_id,
        "error": {"code": -32601, "message": f"Method not found: {method}"},
    }


def main() -> int:
    for raw in sys.stdin:
        line = raw.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
        except json.JSONDecodeError:
            continue
        resp = handle_request(msg)
        if resp is not None:
            sys.stdout.write(json.dumps(resp) + "\n")
            sys.stdout.flush()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
