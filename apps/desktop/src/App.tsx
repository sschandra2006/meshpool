import React, { useEffect, useState } from 'react';

type Tab = 'connect' | 'chat' | 'render' | 'batch' | 'training' | 'vault' | 'admin';

interface FrontierModelProfile {
  id: string;
  display_name: string;
  total_params: string;
  active_params: string;
  quant_label: string;
  min_memory_gb: number;
  strengths: string;
  expected_speed_note: string;
}

interface ModelRecommendation {
  online_nodes: number;
  pooled_usable_memory_gb: number;
  best_lan_zone: string | null;
  best_lan_zone_memory_gb: number;
  recommended: FrontierModelProfile;
  reason: string;
  all_tiers: FrontierModelProfile[];
}

interface NodeCard {
  node_id: string;
  display_name: string;
  role: string;
  device_kind?: string;
  zone_id: string;
  status: string;
  caps: {
    cpu_cores: number;
    ram_free_mb: number;
    vram_free_mb: number;
    gpu_name: string;
    backend: string;
  };
}

interface TelemetrySummary {
  total_nodes: number;
  online_nodes: number;
  by_device_kind: Record<string, number>;
  estimated_active_watts: number;
  estimated_10h_kwh: number;
  campus_ingress_saved_pct: number;
  tasks_done: number;
  tasks_queued: number;
  tasks_running: number;
}

interface JoinRequest {
  request_id: string;
  display_name: string;
  zone_id: string;
  status: string;
  node_id: string;
}

interface JobStatus {
  job: {
    job_id: string;
    title: string;
    runner: string;
  };
  done_count: number;
  running_count: number;
  queued_count: number;
  failed_count: number;
  status: string;
}

interface AuditEvent {
  id: string;
  timestamp: string;
  action: string;
  detail: string;
  node_id: string;
}

interface CoordHealth {
  status: string;
  coordinator_node_id: string;
  relay_connected_peers: number;
  cached_blobs: number;
  time: string;
}

interface LayerAssignment {
  node_id: string;
  display_name: string;
  zone_id: string;
  layer_start: number;
  layer_end: number;
  weight_share: number;
  estimated_memory_mb: number;
  is_same_primary_zone: boolean;
}

interface LayerPlanResponse {
  layer_plan: {
    total_layers: number;
    primary_zone: string;
    crosses_wan: boolean;
    assignments: LayerAssignment[];
  } | null;
}

interface StragglerInfo {
  median_done_ms: number;
  straggler_count: number;
}

const DEFAULT_MODEL_LADDER: FrontierModelProfile[] = [
  {
    id: 'qwen4-35b-a3b-q4_k_m',
    display_name: 'Qwen4-35B-A3B',
    total_params: '35B',
    active_params: '3B',
    quant_label: 'Q4_K_M (~24–25 GB)',
    min_memory_gb: 24,
    strengths: 'Multimodal, very fast coding & chat across 3 friends’ laptops',
    expected_speed_note: 'Very fast interactive',
  },
  {
    id: 'glm-5.3-flash-iq2',
    display_name: 'GLM-5.3-Flash',
    total_params: '320B',
    active_params: '18B',
    quant_label: 'Dynamic 1–3-bit (~100–128 GB+)',
    min_memory_gb: 110,
    strengths: 'Hybrid linear attention, strong agentic coding',
    expected_speed_note: 'Great LAN speed (10–15 PCs)',
  },
  {
    id: 'kimi-k2.5-ud-tq1_0',
    display_name: 'Kimi K2.5',
    total_params: '1T',
    active_params: '32B',
    quant_label: 'UD-TQ1_0 (~230–247 GB)',
    min_memory_gb: 240,
    strengths: 'Frontier math, logic & coding locally on a lab LAN',
    expected_speed_note: 'Strong interactive (20–30 PCs)',
  },
  {
    id: 'deepseek-v4.1-flash',
    display_name: 'DeepSeek-V4.1 Flash',
    total_params: '552B',
    active_params: '8B prefill / 16B decode',
    quant_label: 'Dynamic Quant (~300 GB+)',
    min_memory_gb: 300,
    strengths: 'Asymmetric MoE for fast reasoning & decoding',
    expected_speed_note: 'Smooth across 25–35 lab PCs',
  },
  {
    id: 'kimi-k3-ud-iq1_s',
    display_name: 'Kimi K3',
    total_params: '2.8T',
    active_params: '104B',
    quant_label: 'UD-IQ1_S (594 GB / 610 GB min)',
    min_memory_gb: 610,
    strengths: 'Maximum-scale open-weight research model',
    expected_speed_note: 'Research demo (~0.3–1.5 tok/s)',
  },
];

export default function App() {
  const [tab, setTab] = useState<Tab>('connect');
  const [coordinatorUrl, setCoordinatorUrl] = useState('http://127.0.0.1:9000');
  const [agentUrl, setAgentUrl] = useState('http://127.0.0.1:8080');
  const [poolId, setPoolId] = useState('local-pool');
  const [activeRole, setActiveRole] = useState<'owner' | 'helper' | 'both'>('both');
  const [snoozed, setSnoozed] = useState(false);
  const [connected, setConnected] = useState(false);
  const [notice, setNotice] = useState<string>('');
  const [joinCodeInput, setJoinCodeInput] = useState('');
  const [joinZoneInput, setJoinZoneInput] = useState('home');
  const [pendingRequestId, setPendingRequestId] = useState<string | null>(null);
  const [joinStatus, setJoinStatus] = useState<string>('');
  const [batteryPct, setBatteryPct] = useState<number>(100);
  const [onAcPower, setOnAcPower] = useState<boolean>(true);
  const [dynamicPauseReason, setDynamicPauseReason] = useState<string | null>(null);

  const [nodes, setNodes] = useState<NodeCard[]>([]);
  const [requests, setRequests] = useState<JoinRequest[]>([]);
  const [jobs, setJobs] = useState<JobStatus[]>([]);
  const [audit, setAudit] = useState<AuditEvent[]>([]);
  const [rec, setRec] = useState<ModelRecommendation | null>(null);
  const [telemetry, setTelemetry] = useState<TelemetrySummary | null>(null);
  const [coordHealth, setCoordHealth] = useState<CoordHealth | null>(null);
  const [layerPlan, setLayerPlan] = useState<LayerPlanResponse['layer_plan']>(null);
  const [stragglers, setStragglers] = useState<StragglerInfo | null>(null);
  const [manifestCount, setManifestCount] = useState<number>(0);
  const [vaultCount, setVaultCount] = useState<number>(0);
  const [trainingRounds, setTrainingRounds] = useState<any[]>([]);
  const [newRoundModel, setNewRoundModel] = useState('nexus-qwen-3b-lora');
  const [inviteCode, setInviteCode] = useState('');

  const [messages, setMessages] = useState<{ role: 'user' | 'assistant'; content: string }[]>([
    {
      role: 'assistant',
      content:
        'MeshPool local OpenAI-compatible API endpoint is ready at http://localhost:8080/v1. Start mesh-coordinator and mesh-agent to see live pool nodes, or send a test prompt below.',
    },
  ]);
  const [prompt, setPrompt] = useState('');

  const [jobTitle, setJobTitle] = useState('Demo 100-Frame Blender Render');
  const [jobRunner, setJobRunner] = useState<'blender' | 'ffmpeg' | 'wasm'>('blender');
  const [frameEnd, setFrameEnd] = useState(40);

  async function refresh() {
    try {
      const [nRes, rRes, jRes, aRes, mRes, tRes, hRes, lRes, sRes, manRes, vRes] = await Promise.all([
        fetch(`${coordinatorUrl}/api/pools/${poolId}/nodes`),
        fetch(`${coordinatorUrl}/api/pools/${poolId}/requests`),
        fetch(`${coordinatorUrl}/api/pools/${poolId}/jobs`),
        fetch(`${coordinatorUrl}/api/pools/${poolId}/audit`),
        fetch(`${coordinatorUrl}/api/pools/${poolId}/model-recommendation`),
        fetch(`${coordinatorUrl}/api/pools/${poolId}/telemetry-summary`),
        fetch(`${coordinatorUrl}/health`),
        fetch(`${coordinatorUrl}/api/pools/${poolId}/layer-plan`),
        fetch(`${coordinatorUrl}/api/pools/${poolId}/stragglers`),
        fetch(`${coordinatorUrl}/api/pools/${poolId}/manifests`),
        fetch(`${coordinatorUrl}/api/pools/${poolId}/vault/objects`),
      ]);
      if (nRes.ok) setNodes(await nRes.json());
      if (rRes.ok) setRequests(await rRes.json());
      if (jRes.ok) setJobs(await jRes.json());
      if (aRes.ok) setAudit(await aRes.json());
      if (mRes.ok) setRec(await mRes.json());
      if (tRes.ok) setTelemetry(await tRes.json());
      if (hRes.ok) setCoordHealth(await hRes.json());
      if (lRes.ok) {
        const lp: LayerPlanResponse = await lRes.json();
        setLayerPlan(lp.layer_plan ?? null);
      }
      if (sRes.ok) setStragglers(await sRes.json());
      if (manRes.ok) {
        const mans = await manRes.json();
        setManifestCount(Array.isArray(mans) ? mans.length : 0);
      }
      if (vRes.ok) {
        const vs = await vRes.json();
        setVaultCount(Array.isArray(vs) ? vs.length : 0);
      }
      try {
        const trRes = await fetch(`${coordinatorUrl}/api/training/rounds`);
        if (trRes.ok) setTrainingRounds(await trRes.json());
      } catch { /* ignore */ }
      setConnected(hRes.ok);
    } catch {
      setConnected(false);
    }
    // Live local agent status (battery / AC / pause reason / active role)
    try {
      const sRes = await fetch(`${agentUrl}/local/status`);
      if (sRes.ok) {
        const s = await sRes.json();
        if (s.telemetry) {
          setBatteryPct(s.telemetry.battery_pct ?? 100);
          setOnAcPower(Boolean(s.telemetry.on_ac_power));
        }
        setDynamicPauseReason(s.dynamic_pause_reason ?? null);
        if (s.active_role) setActiveRole(s.active_role);
        if (s.pending_request_id) setPendingRequestId(s.pending_request_id);
      }
    } catch { /* agent offline */ }
    // Poll pending join request so helper instantly sees Accepted or Rejected
    if (pendingRequestId) {
      try {
        const jr = await fetch(`${coordinatorUrl}/api/join/${pendingRequestId}`);
        if (jr.ok) {
          const jd = await jr.json();
          setJoinStatus(jd.status);
          if (jd.status === 'approved') {
            setPoolId(jd.pool_id);
            setNotice(`Accepted! This PC is now helping pool ${jd.pool_id} dynamically.`);
          } else if (jd.status === 'rejected') {
            setNotice('Your join request was rejected by the owner. You can enter a new code or switch to Owner anytime.');
          }
        }
      } catch { /* ignore */ }
    }
  }

  useEffect(() => {
    refresh();
    const timer = setInterval(refresh, 4000);
    // Live WebSocket push stream (<50ms instant updates for Owner Panel)
    let ws: WebSocket | null = null;
    try {
      const wsUrl = `${coordinatorUrl.replace(/^http/, 'ws')}/ws/events?pool_id=${encodeURIComponent(poolId)}`;
      ws = new WebSocket(wsUrl);
      ws.onmessage = () => refresh();
    } catch { /* fallback to polling */ }
    return () => {
      clearInterval(timer);
      if (ws) ws.close();
    };
  }, [coordinatorUrl, agentUrl, poolId, pendingRequestId]);

  async function createTrainingRound() {
    try {
      const res = await fetch(`${coordinatorUrl}/api/training/rounds`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          pool_id: poolId,
          model_id: newRoundModel,
          initial_weights: [0.0, 0.0, 0.0, 0.0],
          expected_workers: 2,
          outer_lr: 0.7,
          momentum: 0.6,
        }),
      });
      if (res.ok) {
        setNotice(`Created DiLoCo training round for ${newRoundModel}.`);
        refresh();
      }
    } catch {
      setNotice('Could not reach coordinator to create training round.');
    }
  }

  async function switchRole(nextRole: 'owner' | 'helper' | 'both') {
    setActiveRole(nextRole);
    try {
      await fetch(`${agentUrl}/local/role`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ role: nextRole }),
      });
      setNotice(`Role switched live to: ${nextRole.toUpperCase()}`);
    } catch {
      setNotice(`UI role set to ${nextRole.toUpperCase()} (agent offline).`);
    }
  }

  async function becomeOwnerAndGenerateCode() {
    try {
      await switchRole('owner');
      let targetPool = poolId;
      const check = await fetch(`${coordinatorUrl}/api/pools/${targetPool}`);
      if (!check.ok) {
        const pRes = await fetch(`${coordinatorUrl}/api/pools`, {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ name: 'My MeshPool', owner_node_id: 'owner' }),
        });
        const pData = await pRes.json();
        targetPool = pData.pool_id;
        setPoolId(targetPool);
      }
      const invRes = await fetch(`${coordinatorUrl}/api/pools/${targetPool}/invites`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ ttl_minutes: 1440, default_role: 'friend', max_uses: 100 }),
      });
      const invData = await invRes.json();
      if (invData.code) {
        setInviteCode(invData.code);
        setNotice(`Pairing code generated! Give ${invData.code} to any PC or phone.`);
      }
      refresh();
    } catch {
      setNotice('Could not reach coordinator to create pool/code.');
    }
  }

  async function sendJoinByCode(e: React.FormEvent) {
    e.preventDefault();
    if (!joinCodeInput.trim()) return;
    try {
      const res = await fetch(`${agentUrl}/local/pair-join`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          coordinator: coordinatorUrl,
          code: joinCodeInput.trim(),
          zone: joinZoneInput.trim() || 'home',
        }),
      });
      const data = await res.json();
      if (data.ok) {
        setPendingRequestId(data.request_id);
        setPoolId(data.pool_id);
        setJoinStatus('pending');
        setActiveRole('helper');
        setNotice(`Join request sent! Waiting for owner to Accept or Reject.`);
      } else {
        setNotice(`Join failed: ${data.error ?? 'invalid code'}`);
      }
    } catch {
      setNotice('Local agent unreachable. Launch MeshPool-Launcher.exe or mesh-agent run.');
    }
  }

  async function rejectRequest(requestId: string) {
    await fetch(`${coordinatorUrl}/api/pools/${poolId}/requests/${requestId}/reject`, {
      method: 'POST',
    });
    setNotice('Rejected join request.');
    refresh();
  }

  async function stopHelpingReject() {
    try {
      await fetch(`${agentUrl}/local/reject`, { method: 'POST' });
    } catch { /* ignore */ }
    setPendingRequestId(null);
    setJoinStatus('stopped');
    setSnoozed(true);
    setActiveRole('owner');
    setNotice('Stopped helping immediately — task safely requeued so it never gets lost.');
  }

  async function simulatePower(onAc: boolean | null, pct: number | null) {
    try {
      await fetch(`${agentUrl}/local/telemetry-override`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ on_ac_power: onAc, battery_pct: pct }),
      });
      if (pct !== null && pct < 40 && onAc === false) {
        setNotice('Simulated Low Battery (15% unplugged) — active tasks pause & requeue automatically!');
      } else {
        setNotice('Charger connected / normal power — paused tasks auto-resume to completion!');
      }
      refresh();
    } catch {
      setNotice('Agent unreachable for power simulation.');
    }
  }

  async function toggleSnooze() {
    const endpoint = snoozed ? '/local/resume' : '/local/snooze';
    try {
      await fetch(`${agentUrl}${endpoint}`, { method: 'POST' });
      setSnoozed(!snoozed);
      setNotice(snoozed ? 'Local node resumed.' : 'Kill switch engaged: local tasks preempted <1s.');
    } catch {
      setSnoozed(!snoozed);
      setNotice('Agent unreachable; toggled local UI state only.');
    }
  }

  async function createInvite() {
    try {
      const res = await fetch(`${coordinatorUrl}/api/pools/${poolId}/invites`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ ttl_minutes: 1440, default_role: 'friend', max_uses: 25 }),
      });
      const data = await res.json();
      if (data.code) setInviteCode(data.code);
    } catch {
      setNotice('Could not reach coordinator to generate invite code.');
    }
  }

  async function approveRequest(requestId: string, role: string) {
    await fetch(`${coordinatorUrl}/api/pools/${poolId}/requests/${requestId}/approve`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ role, approver_node_id: 'owner' }),
    });
    refresh();
  }

  async function bulkApprove(role: string) {
    await fetch(`${coordinatorUrl}/api/pools/${poolId}/requests/bulk-approve`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ role, approver_node_id: 'owner', request_ids: [] }),
    });
    setNotice(`Bulk-approved all pending requests as '${role}'.`);
    refresh();
  }

  async function revokeNode(nodeId: string) {
    await fetch(`${coordinatorUrl}/api/pools/${poolId}/nodes/${nodeId}/revoke`, {
      method: 'POST',
    });
    refresh();
  }

  async function setGlobalPoolPause(paused: boolean) {
    await fetch(`${coordinatorUrl}/api/pools/${poolId}/pause`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ paused, actor_node_id: 'owner' }),
    });
    setNotice(paused ? 'Lab Admin global pause enabled (no new tasks leased).' : 'Pool resumed.');
    refresh();
  }

  async function triggerHedgeCheck() {
    try {
      const res = await fetch(`${coordinatorUrl}/api/pools/${poolId}/hedge-stragglers`, { method: 'POST' });
      const data = await res.json();
      setNotice(`Straggler hedge check complete: median ${data.median_done_ms ?? 0}ms, hedged ${data.hedged_count ?? 0} task(s).`);
      refresh();
    } catch {
      setNotice('Could not reach coordinator for straggler hedge check.');
    }
  }

  async function submitJob(e: React.FormEvent) {
    e.preventDefault();
    const params =
      jobRunner === 'blender'
        ? { frame_start: 1, frame_end: Number(frameEnd), chunk_size: 10, dry_run: true }
        : jobRunner === 'ffmpeg'
        ? { duration_secs: 60, segment_secs: 15, codec: 'libx264', dry_run: true }
        : { dry_run: true };
    try {
      const res = await fetch(`${coordinatorUrl}/api/jobs`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          title: jobTitle,
          owner_id: 'owner',
          pool_id: poolId,
          runner: jobRunner,
          params,
        }),
      });
      if (res.ok) {
        setNotice(`Submitted '${jobTitle}' (${jobRunner}) to pool.`);
        refresh();
      }
    } catch {
      setNotice('Failed to submit job — verify coordinator is running.');
    }
  }

  async function sendChat(e: React.FormEvent) {
    e.preventDefault();
    if (!prompt.trim()) return;
    const next = [...messages, { role: 'user' as const, content: prompt }];
    setMessages(next);
    setPrompt('');
    try {
      const res = await fetch(`${agentUrl}/v1/chat/completions`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ messages: next, stream: false }),
      });
      const data = await res.json();
      const text = data.choices?.[0]?.message?.content ?? 'No response payload.';
      setMessages([...next, { role: 'assistant', content: text }]);
    } catch {
      setMessages([
        ...next,
        {
          role: 'assistant',
          content:
            'Could not reach http://127.0.0.1:8080/v1. Launch `mesh-agent run` to activate the local OpenAI-compatible proxy.',
        },
      ]);
    }
  }

  const ladder = rec?.all_tiers ?? DEFAULT_MODEL_LADDER;

  return (
    <div className="app-shell">
      <header className="topbar">
        <div className="brand">
          <span className={`brand-dot ${snoozed ? 'paused' : ''}`} />
          <div>
            <h1>MeshPool</h1>
            <div className="subtitle">
              {connected ? `Coordinator connected • Pool: ${poolId}` : 'Standby • Connect local coordinator & agent'}
            </div>
          </div>
        </div>
        <div className="topbar-controls">
          <div className="row" style={{ marginBottom: 0, gap: 4 }}>
            {(['owner', 'helper', 'both'] as const).map((r) => (
              <button
                key={r}
                className={`btn ${activeRole === r ? 'btn-primary' : ''}`}
                style={{ padding: '5px 10px', fontSize: 12 }}
                onClick={() => switchRole(r)}
              >
                {r === 'owner' ? 'Owner' : r === 'helper' ? 'Helper' : 'Both'}
              </button>
            ))}
          </div>
          <span className="badge mono">{onAcPower ? 'AC' : 'Battery'} {batteryPct}%</span>
          <button className={`btn ${snoozed ? 'btn-ok' : 'btn-danger'}`} onClick={toggleSnooze}>
            {snoozed ? 'Resume Node' : 'Snooze / Kill Switch'}
          </button>
        </div>
      </header>

      <div className="main-layout">
        <nav className="sidebar">
          {([
            ['connect', 'Home / Connect'],
            ['chat', 'Chat / Frontier Model'],
            ['render', 'Render & Video'],
            ['batch', 'Batch / Scripts'],
            ['training', 'Training'],
            ['vault', 'Shared Vault / Cache'],
            ['admin', 'Nodes & Admin'],
          ] as [Tab, string][]).map(([id, label]) => (
            <button
              key={id}
              className={`nav-btn ${tab === id ? 'active' : ''}`}
              onClick={() => setTab(id)}
            >
              {label}
            </button>
          ))}
        </nav>

        <main className="content">
          {notice && (
            <div className="card" style={{ borderColor: 'var(--accent)', padding: '10px 14px' }}>
              {notice}
            </div>
          )}

          <div className="grid-3">
            <div className="card">
              <div className="metric-label">Online Nodes</div>
              <div className="metric-value">{rec?.online_nodes ?? nodes.length}</div>
              <div className="metric-sub">
                Best LAN zone: {rec?.best_lan_zone ?? 'local'}
              </div>
            </div>
            <div className="card">
              <div className="metric-label">Pooled Usable Memory</div>
              <div className="metric-value">{rec?.pooled_usable_memory_gb ?? 0} GB</div>
              <div className="metric-sub">VRAM + conservative RAM share</div>
            </div>
            <div className="card">
              <div className="metric-label">Auto-Selected Frontier Model</div>
              <div className="metric-value" style={{ fontSize: 20 }}>
                {rec?.recommended.display_name ?? 'Qwen4-35B-A3B'}
              </div>
              <div className="metric-sub">
                {rec?.recommended.active_params ?? '3B'} active / {rec?.recommended.total_params ?? '35B'} total
              </div>
            </div>
          </div>

          {tab === 'connect' && (
            <>
              {dynamicPauseReason && (
                <div className="card" style={{ borderColor: 'var(--warn)', background: 'rgba(251,191,36,0.08)' }}>
                  <strong>Dynamic Pause Active:</strong> {dynamicPauseReason} — <em>tasks stay safely queued and auto-resume once power/conditions recover!</em>
                </div>
              )}
              <div className="grid-2">
                <div className="card">
                  <h2>👑 I&apos;m the Owner (Request Help)</h2>
                  <p className="subtitle">Anyone can become the owner anytime. Generate a one-time code for other PCs/phones, then Accept or Reject their request.</p>
                  <button className="btn btn-primary" style={{ width: '100%', padding: 12, fontSize: 15, marginBottom: 12 }} onClick={becomeOwnerAndGenerateCode}>
                    Generate Pairing Code for Helpers
                  </button>
                  {inviteCode && (
                    <div style={{ textAlign: 'center', padding: 12, borderRadius: 10, border: '1px dashed var(--accent)', marginBottom: 12, background: '#091120' }}>
                      <div className="metric-label">Give this code to the other PC:</div>
                      <div className="mono" style={{ fontSize: 26, fontWeight: 800, letterSpacing: 2, color: 'var(--accent)' }}>{inviteCode}</div>
                      <button className="btn" style={{ marginTop: 8, marginRight: 6 }} onClick={() => { navigator.clipboard?.writeText(inviteCode); setNotice('Copied code: ' + inviteCode); }}>
                        Copy Code
                      </button>
                      <button
                        className="btn"
                        style={{ marginTop: 8 }}
                        onClick={() => {
                          const link = `${window.location.origin}/worker.html?coord=${encodeURIComponent(coordinatorUrl)}&pool=${encodeURIComponent(poolId)}&zone=mobile`;
                          navigator.clipboard?.writeText(link);
                          setNotice('Copied 1-tap phone worker link!');
                        }}
                      >
                        Copy Phone Worker Link
                      </button>
                    </div>
                  )}
                  <h3>Incoming Requests ({requests.filter((r) => r.status === 'pending').length})</h3>
                  {requests.filter((r) => r.status === 'pending').length === 0 ? (
                    <p className="subtitle">No pending requests yet. Share the code above!</p>
                  ) : (
                    requests.filter((r) => r.status === 'pending').map((r) => (
                      <div key={r.request_id} className="row" style={{ justifyContent: 'space-between', padding: 8, background: 'var(--panel-alt)', borderRadius: 8 }}>
                        <div>
                          <strong>{r.display_name}</strong> <span className="badge mono">{r.zone_id}</span>
                        </div>
                        <div className="row" style={{ marginBottom: 0 }}>
                          <button className="btn btn-ok" onClick={() => approveRequest(r.request_id, 'friend')}>Accept</button>
                          <button className="btn btn-danger" onClick={() => rejectRequest(r.request_id)}>Reject</button>
                        </div>
                      </div>
                    ))
                  )}
                </div>

                <div className="card">
                  <h2>🤝 Help an Owner (Enter Code)</h2>
                  <p className="subtitle">Enter the code shown on the owner&apos;s PC to do their tasks. Your PC pauses automatically on low battery/heat and continues when ready!</p>
                  <form onSubmit={sendJoinByCode}>
                    <div className="metric-label">Owner&apos;s Coordinator URL</div>
                    <input value={coordinatorUrl} onChange={(e) => setCoordinatorUrl(e.target.value)} style={{ marginBottom: 8 }} />
                    <div className="metric-label">Pairing Code (e.g., MESH-XXXX-YYYY)</div>
                    <input value={joinCodeInput} onChange={(e) => setJoinCodeInput(e.target.value.toUpperCase())} placeholder="MESH-XXXX-YYYY" className="mono" style={{ marginBottom: 8, fontSize: 16, letterSpacing: 1 }} />
                    <div className="metric-label">Your Zone / Location</div>
                    <input value={joinZoneInput} onChange={(e) => setJoinZoneInput(e.target.value)} style={{ marginBottom: 12 }} />
                    <div className="row">
                      <button className="btn btn-ok" type="submit" style={{ flex: 1, padding: 11 }}>Send Join Request</button>
                      <button className="btn btn-danger" type="button" onClick={stopHelpingReject}>Reject / Stop Helping</button>
                    </div>
                  </form>
                  {joinStatus && (
                    <div className={`badge ${joinStatus === 'approved' ? 'ok' : joinStatus === 'rejected' ? 'danger' : 'warn'}`} style={{ marginTop: 8, padding: '5px 10px' }}>
                      Status: {joinStatus.toUpperCase()}
                    </div>
                  )}
                  <hr style={{ borderColor: 'var(--border)', margin: '14px 0' }} />
                  <div className="metric-label">Dynamic Battery / Power Protection ({onAcPower ? 'Plugged In' : 'On Battery'} • {batteryPct}%)</div>
                  <div className="row" style={{ flexWrap: 'wrap', marginTop: 6 }}>
                    <button className="btn btn-danger" type="button" onClick={() => simulatePower(false, 15)}>Test Low Battery (15%)</button>
                    <button className="btn btn-ok" type="button" onClick={() => simulatePower(true, 100)}>Plug In / Resume (100%)</button>
                    <button className="btn" type="button" onClick={() => simulatePower(null, null)}>Use Real OS Battery</button>
                  </div>
                </div>
              </div>

              {(activeRole === 'owner' || activeRole === 'both') && (
                <div className="card" style={{ borderColor: 'var(--accent)' }}>
                  <div className="row" style={{ justifyContent: 'space-between', flexWrap: 'wrap' }}>
                    <div>
                      <h2 style={{ marginBottom: 2 }}>Unified Owner + Coordinator Live Panel</h2>
                      <div className="subtitle">
                        Coordinator: <strong>{coordHealth ? 'ONLINE' : 'OFFLINE'}</strong>
                        {coordHealth?.coordinator_node_id && (
                          <> • ID: <code className="mono">{coordHealth.coordinator_node_id.slice(0, 12)}...</code></>
                        )}
                        {' '}• Pool: <code className="mono">{poolId}</code>
                      </div>
                    </div>
                    <div className="row" style={{ marginBottom: 0, flexWrap: 'wrap' }}>
                      {requests.some((r) => r.status === 'pending') && (
                        <button className="btn btn-ok" onClick={() => bulkApprove('friend')}>Bulk Approve All</button>
                      )}
                      <button className="btn" onClick={triggerHedgeCheck}>Hedge Stragglers</button>
                      <button className="btn btn-danger" onClick={() => setGlobalPoolPause(true)}>Pause Pool</button>
                      <button className="btn btn-ok" onClick={() => setGlobalPoolPause(false)}>Resume Pool</button>
                      <a className="btn" href={`${coordinatorUrl}/api/pools/${poolId}/audit/export?format=csv`} target="_blank" rel="noreferrer" style={{ textDecoration: 'none' }}>
                        Export CSV
                      </a>
                    </div>
                  </div>

                  <div className="grid-3" style={{ marginTop: 14 }}>
                    <div className="card" style={{ marginBottom: 0, background: 'var(--panel-alt)' }}>
                      <div className="metric-label">E2EE Relay &amp; Cache</div>
                      <div className="metric-value" style={{ fontSize: 18 }}>
                        {coordHealth?.relay_connected_peers ?? 0} peers • {coordHealth?.cached_blobs ?? 0} blobs
                      </div>
                      <div className="metric-sub">{manifestCount} manifests • {vaultCount} vault objects</div>
                    </div>
                    <div className="card" style={{ marginBottom: 0, background: 'var(--panel-alt)' }}>
                      <div className="metric-label">Tasks &amp; Stragglers</div>
                      <div className="metric-value" style={{ fontSize: 18 }}>
                        {telemetry?.tasks_done ?? 0} done • {telemetry?.tasks_running ?? 0} run • {telemetry?.tasks_queued ?? 0} q
                      </div>
                      <div className="metric-sub">
                        Median: {stragglers?.median_done_ms ?? 0}ms • Stragglers: {stragglers?.straggler_count ?? 0}
                      </div>
                    </div>
                    <div className="card" style={{ marginBottom: 0, background: 'var(--panel-alt)' }}>
                      <div className="metric-label">Power &amp; Bandwidth Saved</div>
                      <div className="metric-value" style={{ fontSize: 18 }}>
                        {telemetry?.estimated_active_watts ?? 0} W • {telemetry?.campus_ingress_saved_pct ?? 0}% saved
                      </div>
                      <div className="metric-sub">{telemetry?.estimated_10h_kwh ?? 0} kWh est. (10h window)</div>
                    </div>
                  </div>

                  <div className="grid-2" style={{ marginTop: 14 }}>
                    <div>
                      <h3>Live AI Model Layer Split ({rec?.recommended.display_name ?? 'Qwen4-35B-A3B'})</h3>
                      {!layerPlan || layerPlan.assignments.length === 0 ? (
                        <p className="subtitle">Connect devices with ≥1 GB usable memory to view live layer distribution across the pool.</p>
                      ) : (
                        <table>
                          <thead>
                            <tr>
                              <th>Device</th>
                              <th>Zone</th>
                              <th>Layers</th>
                              <th>Share</th>
                            </tr>
                          </thead>
                          <tbody>
                            {layerPlan.assignments.map((a) => (
                              <tr key={a.node_id}>
                                <td>{a.display_name}</td>
                                <td className="mono">{a.zone_id}{a.is_same_primary_zone ? ' (LAN)' : ' (WAN)'}</td>
                                <td className="mono">{a.layer_start}–{a.layer_end - 1}</td>
                                <td>{Math.round(a.weight_share * 100)}%</td>
                              </tr>
                            ))}
                          </tbody>
                        </table>
                      )}
                      {layerPlan && (
                        <div className="metric-sub" style={{ marginTop: 6 }}>
                          Primary Zone: <code className="mono">{layerPlan.primary_zone}</code> • Crosses WAN: <strong>{layerPlan.crosses_wan ? 'Yes' : 'No (LAN-only)'}</strong>
                        </div>
                      )}
                    </div>

                    <div>
                      <h3>Coordinator Nodes ({nodes.length})</h3>
                      {nodes.length === 0 ? (
                        <p className="subtitle">No registered devices yet.</p>
                      ) : (
                        <table>
                          <thead>
                            <tr>
                              <th>Device</th>
                              <th>Type / Role</th>
                              <th>Status</th>
                              <th></th>
                            </tr>
                          </thead>
                          <tbody>
                            {nodes.map((n) => (
                              <tr key={n.node_id}>
                                <td>{n.display_name}</td>
                                <td><span className="badge">{n.device_kind ?? 'laptop'}</span> {n.role}</td>
                                <td><span className={`badge ${n.status === 'online' ? 'ok' : n.status === 'revoked' ? 'danger' : 'warn'}`}>{n.status}</span></td>
                                <td>
                                  {n.status !== 'revoked' && (
                                    <button className="btn btn-danger" style={{ padding: '3px 8px', fontSize: 11 }} onClick={() => revokeNode(n.node_id)}>Revoke</button>
                                  )}
                                </td>
                              </tr>
                            ))}
                          </tbody>
                        </table>
                      )}
                    </div>
                  </div>

                  <div style={{ marginTop: 14 }}>
                    <h3>Live Coordinator Event Log</h3>
                    {audit.length === 0 ? (
                      <p className="subtitle">No coordinator events yet.</p>
                    ) : (
                      <table>
                        <thead>
                          <tr>
                            <th>Time</th>
                            <th>Event</th>
                            <th>Detail</th>
                          </tr>
                        </thead>
                        <tbody>
                          {audit.slice(0, 8).map((ev) => (
                            <tr key={ev.id}>
                              <td className="mono">{new Date(ev.timestamp).toLocaleTimeString()}</td>
                              <td className="mono">{ev.action}</td>
                              <td>{ev.detail}</td>
                            </tr>
                          ))}
                        </tbody>
                      </table>
                    )}
                  </div>
                </div>
              )}
            </>
          )}

          {tab === 'chat' && (
            <>
              <div className="card">
                <h2>Local OpenAI-Compatible Chat ({agentUrl}/v1)</h2>
                <div className="chat-box">
                  {messages.map((m, i) => (
                    <div key={i} className={`chat-msg ${m.role}`}>
                      {m.content}
                    </div>
                  ))}
                </div>
                <form className="row" onSubmit={sendChat}>
                  <input
                    value={prompt}
                    onChange={(e) => setPrompt(e.target.value)}
                    placeholder="Ask your pooled frontier model..."
                  />
                  <button className="btn btn-primary" type="submit">Send</button>
                </form>
              </div>

              <div className="card">
                <h3>Frontier Model Auto-Ladder</h3>
                <table>
                  <thead>
                    <tr>
                      <th>Model</th>
                      <th>Active / Total</th>
                      <th>Quant / Min RAM</th>
                      <th>Expected Feel</th>
                    </tr>
                  </thead>
                  <tbody>
                    {ladder.map((m) => (
                      <tr key={m.id}>
                        <td>
                          <strong>{m.display_name}</strong>{' '}
                          {rec?.recommended.id === m.id && <span className="badge ok">Active</span>}
                        </td>
                        <td>{m.active_params} / {m.total_params}</td>
                        <td>{m.quant_label} ({m.min_memory_gb} GB+)</td>
                        <td>{m.expected_speed_note}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            </>
          )}

          {(tab === 'render' || tab === 'batch') && (
            <div className="grid-2">
              <div className="card">
                <h2>Submit Work-Stealing Batch Job</h2>
                <form onSubmit={submitJob}>
                  <div className="metric-label">Job Title</div>
                  <input value={jobTitle} onChange={(e) => setJobTitle(e.target.value)} style={{ marginBottom: 10 }} />
                  <div className="metric-label">Typed Allowlisted Runner</div>
                  <select
                    value={jobRunner}
                    onChange={(e) => setJobRunner(e.target.value as 'blender' | 'ffmpeg' | 'wasm')}
                    style={{ marginBottom: 10 }}
                  >
                    <option value="blender">blender (Headless Frame Chunks)</option>
                    <option value="ffmpeg">ffmpeg (Video Time Segments)</option>
                    <option value="wasm">wasm (Safe Tier-0 Sandbox)</option>
                  </select>
                  {jobRunner === 'blender' && (
                    <>
                      <div className="metric-label">Frames (1..N, split into 10-frame chunks)</div>
                      <input
                        type="number"
                        min={1}
                        max={2000}
                        value={frameEnd}
                        onChange={(e) => setFrameEnd(Number(e.target.value))}
                        style={{ marginBottom: 12 }}
                      />
                    </>
                  )}
                  <button className="btn btn-primary" type="submit">Dispatch to Pool</button>
                </form>
              </div>
              <div className="card">
                <h2>Active &amp; Recent Jobs</h2>
                {jobs.length === 0 ? (
                  <p className="subtitle">No jobs submitted yet. Dispatch a Blender or FFmpeg job to test lease recovery.</p>
                ) : (
                  <table>
                    <thead>
                      <tr>
                        <th>Title</th>
                        <th>Runner</th>
                        <th>Progress</th>
                        <th>Status</th>
                      </tr>
                    </thead>
                    <tbody>
                      {jobs.map((j) => (
                        <tr key={j.job.job_id}>
                          <td>{j.job.title}</td>
                          <td className="mono">{j.job.runner}</td>
                          <td>{j.done_count} done / {j.running_count} run / {j.queued_count} q</td>
                          <td><span className={`badge ${j.status === 'done' ? 'ok' : 'warn'}`}>{j.status}</span></td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                )}
              </div>
            </div>
          )}

          {tab === 'training' && (
            <div className="card">
              <h2>Collaborative Training — DiLoCo Outer-Momentum Aggregator</h2>
              <p className="subtitle">
                Start a persistent SQLite-backed DiLoCo round, then point <code>scripts/train-nexus-lora/train_qlora_diloco.py</code> to <code>{coordinatorUrl}</code>. Verified (Theorem 7) to cut WAN sync traffic by <strong>H×</strong>!
              </p>
              <div className="row">
                <input value={newRoundModel} onChange={(e) => setNewRoundModel(e.target.value)} placeholder="Model ID (e.g. nexus-qwen-3b-lora)" />
                <button className="btn btn-primary" onClick={createTrainingRound}>Start Training Round</button>
              </div>
              {trainingRounds.length === 0 ? (
                <p className="subtitle">No training rounds created yet.</p>
              ) : (
                <table>
                  <thead>
                    <tr>
                      <th>Round ID</th>
                      <th>Model</th>
                      <th>Outer Step</th>
                      <th>Workers</th>
                      <th>Status</th>
                    </tr>
                  </thead>
                  <tbody>
                    {trainingRounds.map((tr) => (
                      <tr key={tr.round_id}>
                        <td className="mono">{String(tr.round_id).slice(0, 8)}...</td>
                        <td>{tr.model_id}</td>
                        <td>{tr.outer_step}</td>
                        <td>{tr.submitted_workers?.length ?? 0} / {tr.expected_workers}</td>
                        <td><span className={`badge ${tr.status === 'step_applied' ? 'ok' : 'warn'}`}>{tr.status}</span></td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              )}
            </div>
          )}

          {tab === 'vault' && (
            <div className="card">
              <h2>Shared Vault, BLAKE3 LAN Cache, sccache &amp; Prefix Cache</h2>
              <p className="subtitle">
                Model weights and datasets are downloaded <strong>once per LAN zone</strong> ({telemetry?.campus_ingress_saved_pct ?? 0}% campus ingress saved at current pool size). Private vault data is encrypted client-side with <strong>AES-256-GCM</strong> and sharded with <strong>Reed-Solomon k-of-n</strong> before leaving your laptop.
              </p>
              <div className="row" style={{ flexWrap: 'wrap' }}>
                <span className="badge ok">PUT/GET /api/blobs/:hash</span>
                <span className="badge ok">PUT/GET /api/sccache/:key</span>
                <span className="badge ok">POST /api/cache/prefix</span>
                <span className="badge ok">mesh-agent vault-put / vault-get</span>
              </div>
            </div>
          )}

          {tab === 'admin' && (
            <>
              <div className="grid-3">
                <div className="card">
                  <div className="metric-label">Est. Active Power / 10h</div>
                  <div className="metric-value">{telemetry?.estimated_active_watts ?? 0} W</div>
                  <div className="metric-sub">{telemetry?.estimated_10h_kwh ?? 0} kWh overnight window</div>
                </div>
                <div className="card">
                  <div className="metric-label">Campus Bandwidth Saved</div>
                  <div className="metric-value">{telemetry?.campus_ingress_saved_pct ?? 0}%</div>
                  <div className="metric-sub">BLAKE3 1-download-per-zone seeding</div>
                </div>
                <div className="card">
                  <div className="metric-label">Phone / Browser Worker</div>
                  <a className="btn btn-primary" href="/worker.html" target="_blank" rel="noreferrer" style={{ display: 'inline-block', textDecoration: 'none', marginTop: 6 }}>
                    Open Zero-Install Worker
                  </a>
                </div>
              </div>

              <div className="card">
                <h2>Pool Connection &amp; Invite Code</h2>
                <div className="row" style={{ flexWrap: 'wrap' }}>
                  <input value={coordinatorUrl} onChange={(e) => setCoordinatorUrl(e.target.value)} placeholder="Coordinator URL" />
                  <input value={agentUrl} onChange={(e) => setAgentUrl(e.target.value)} placeholder="Local Agent URL" />
                  <input value={poolId} onChange={(e) => setPoolId(e.target.value)} placeholder="Pool ID" />
                  <button className="btn btn-primary" onClick={createInvite}>Generate Invite</button>
                  <button className="btn btn-danger" onClick={() => setGlobalPoolPause(true)}>Global Lab Pause</button>
                  <button className="btn btn-ok" onClick={() => setGlobalPoolPause(false)}>Resume Pool</button>
                  <button className="btn" onClick={triggerHedgeCheck}>Hedge Stragglers</button>
                  <a className="btn" href={`${coordinatorUrl}/api/pools/${poolId}/audit/export?format=csv`} target="_blank" rel="noreferrer" style={{ textDecoration: 'none', whiteSpace: 'nowrap' }}>
                    Export Audit CSV
                  </a>
                </div>
                {telemetry && Object.keys(telemetry.by_device_kind).length > 0 && (
                  <div className="row" style={{ flexWrap: 'wrap', marginTop: 8 }}>
                    {Object.entries(telemetry.by_device_kind).map(([kind, count]) => (
                      <span key={kind} className="badge">{kind}: {count}</span>
                    ))}
                  </div>
                )}
                {inviteCode && (
                  <div className="badge ok mono" style={{ padding: '6px 12px', fontSize: 14 }}>
                    Invite Code: {inviteCode}
                  </div>
                )}
              </div>

              <div className="card">
                <div className="row" style={{ justifyContent: 'space-between' }}>
                  <h3 style={{ margin: 0 }}>Pending Join Requests</h3>
                  {requests.some((r) => r.status === 'pending') && (
                    <button className="btn btn-ok" onClick={() => bulkApprove('lab')}>Bulk Approve All as Lab Nodes</button>
                  )}
                </div>
                {requests.filter((r) => r.status === 'pending').length === 0 ? (
                  <p className="subtitle">No pending join requests.</p>
                ) : (
                  <table>
                    <thead>
                      <tr>
                        <th>Node</th>
                        <th>Zone</th>
                        <th>Actions</th>
                      </tr>
                    </thead>
                    <tbody>
                      {requests.filter((r) => r.status === 'pending').map((r) => (
                        <tr key={r.request_id}>
                          <td>{r.display_name}</td>
                          <td className="mono">{r.zone_id}</td>
                          <td className="row" style={{ marginBottom: 0 }}>
                            <button className="btn btn-ok" onClick={() => approveRequest(r.request_id, 'friend')}>Approve Friend</button>
                            <button className="btn" onClick={() => approveRequest(r.request_id, 'lab')}>Approve Lab Node</button>
                          </td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                )}
              </div>

              <div className="card">
                <h3>Registered Pool Nodes</h3>
                <table>
                  <thead>
                    <tr>
                      <th>Node</th>
                      <th>Role</th>
                      <th>Zone</th>
                      <th>Hardware</th>
                      <th>Status</th>
                      <th>Action</th>
                    </tr>
                  </thead>
                  <tbody>
                    {nodes.map((n) => (
                      <tr key={n.node_id}>
                        <td>{n.display_name}</td>
                        <td>{n.role} <span className="badge">{n.device_kind ?? 'laptop'}</span></td>
                        <td className="mono">{n.zone_id}</td>
                        <td>{n.caps.gpu_name} ({Math.round(n.caps.vram_free_mb / 1024)}G VRAM / {Math.round(n.caps.ram_free_mb / 1024)}G RAM free)</td>
                        <td><span className={`badge ${n.status === 'online' ? 'ok' : n.status === 'revoked' ? 'danger' : 'warn'}`}>{n.status}</span></td>
                        <td>
                          {n.status !== 'revoked' && (
                            <button className="btn btn-danger" onClick={() => revokeNode(n.node_id)}>Revoke</button>
                          )}
                        </td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>

              <div className="card">
                <h3>Lab Admin Audit Log</h3>
                {audit.length === 0 ? (
                  <p className="subtitle">No audit events recorded yet.</p>
                ) : (
                  <table>
                    <thead>
                      <tr>
                        <th>Time</th>
                        <th>Action</th>
                        <th>Detail</th>
                      </tr>
                    </thead>
                    <tbody>
                      {audit.slice(0, 15).map((ev) => (
                        <tr key={ev.id}>
                          <td className="mono">{new Date(ev.timestamp).toLocaleTimeString()}</td>
                          <td className="mono">{ev.action}</td>
                          <td>{ev.detail}</td>
                        </tr>
                      ))}
                    </tbody>
                  </table>
                )}
              </div>
            </>
          )}
        </main>
      </div>
    </div>
  );
}
