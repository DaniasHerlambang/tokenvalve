<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
    <source media="(prefers-color-scheme: light)" srcset="assets/logo-light.svg">
    <img alt="TokenValve" src="assets/logo-dark.svg" width="520">
  </picture>
</p>

<p align="center">
  <strong>Drop-in Rust LLM API Gateway &amp; Cost Guard.</strong><br>
  Sub-millisecond OpenAI-compatible proxy with multi-provider auto-failover, deterministic prompt caching, virtual API keys with hard USD budget caps, live Cost Dashboard &amp; native <strong>MCP Server</strong> — in a single <strong>6.7 MB Rust binary</strong>.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Rust-1.85+-orange?logo=rust" alt="Rust">
  <img src="https://img.shields.io/badge/Binary-6.7_MB-10b981" alt="Binary Size">
  <img src="https://img.shields.io/badge/Idle_RAM-7.7_MB-0284c7" alt="Idle RAM">
  <img src="https://img.shields.io/badge/Proxy_Overhead-0.011ms-6366f1" alt="Latency">
  <img src="https://img.shields.io/badge/MCP-Native_HTTP_%2B_Stdio-22d3ee" alt="MCP">
  <img src="https://img.shields.io/badge/License-MIT-slate" alt="MIT License">
</p>

<p align="center">
  <img src="assets/demo.gif" alt="TokenValve Live Demo" width="820">
</p>

---

### Why TokenValve?

Python LLM proxies (like LiteLLM) are notoriously heavy on RAM, slow to cold-start, and painful to deploy on small VPS instances. Meanwhile, a single runaway agent loop can burn hundreds of dollars in API credits overnight.

**TokenValve gives you full control over LLM traffic and spend in one 6.7 MB binary:**

- **Drop-In OpenAI Compatibility (`/v1/chat/completions`, `/v1/models`)** — Works with OpenAI Python/JS/Go/Rust SDKs, LangChain, Cursor, Continue, and n8n by changing only `base_url`.
- **Automatic Multi-Provider Failover** — Map any model alias (e.g. `gpt-4o-mini`) to ordered priority routes (OpenAI → OpenRouter → Groq → Gemini → Ollama). On `429`, `5xx`, or timeout, TokenValve fails over automatically and returns `X-TokenValve-Failover: true`.
- **Hard USD Budget Caps & RPM Rate Limits** — Issue virtual keys (`tv_...`) per app, team, or user with strict daily & monthly USD caps (`402 Payment Required` when hit).
- **Zero-Cost Prompt Cache** — Deterministic SHA-256 caching for `temperature: 0` (or `X-TokenValve-Cache: force`) returns instant **`X-TokenValve-Cache: HIT`** at **$0.00 cost**.
- **Embedded Live Cost Dashboard (`/`)** — Real-time spend, cache savings, latency, routes manager, virtual key issuer, and built-in Playground.
- **Native MCP Server (`/mcp` + `tokenvalve mcp`)** — Let AI assistants monitor LLM spend, inspect logs, or issue capped keys safely.

---

### Real Benchmarks (Measured Locally)

| Metric | TokenValve (Rust + SQLite WAL) | Typical Python LLM Proxy |
| :--- | :---: | :---: |
| **Single Binary Size** | **6.7 MB** | 1.2 – 2.0 GB Docker image |
| **Idle Memory (VmRSS)** | **7.7 MB** | 350 – 800 MB |
| **Route + Cache Lookup** | **86,800+ req/sec** *(0.0115 ms/req)* | ~500 – 2,500 req/sec |
| **External Dependencies** | **Zero** (single SQLite file) | Python + Postgres + Redis |

Run it yourself:
```bash
tokenvalve bench --requests 10000
```

---

### 30-Second Quickstart

#### Docker
```bash
docker run -d --name tokenvalve \
  -p 8789:8789 \
  -e OPENAI_API_KEY=sk-... \
  -e OPENROUTER_API_KEY=sk-or-... \
  -v tokenvalve_data:/data \
  ghcr.io/daniasherlambang/tokenvalve:latest
```

#### Build from Source
```bash
git clone https://github.com/DaniasHerlambang/tokenvalve.git
cd tokenvalve
cargo run --release -- serve --port 8789
```

#### Use with Any OpenAI SDK
```python
from openai import OpenAI

client = OpenAI(
    base_url="http://localhost:8789/v1",
    api_key="tv_your_virtual_key",  # or any string if --require-key is off
)

# Try model="local-demo" right away (works without any external API keys!)
resp = client.chat.completions.create(
    model="local-demo",
    temperature=0,
    messages=[{"role": "user", "content": "Hello TokenValve!"}],
)
print(resp.choices[0].message.content)
```

---

### Native MCP Integration

```json
{
  "mcpServers": {
    "tokenvalve": {
      "command": "tokenvalve",
      "args": ["mcp", "--db", "/path/to/tokenvalve.db"]
    }
  }
}
```

Tools: `tokenvalve_stats`, `tokenvalve_list_routes`, `tokenvalve_list_keys`, `tokenvalve_create_key`, `tokenvalve_recent_logs`.

---

### n8n Integration

Import [`integrations/n8n/workflow-example.json`](integrations/n8n/workflow-example.json) into n8n to route AI agent workflows through TokenValve with hard USD budget caps and zero-cost prompt caching.

---

### Part of the Zero-Bloat Rust Micro-Infra Suite

| Project | Purpose |
| :--- | :--- |
| **[HookLoom](https://github.com/DaniasHerlambang/hookloom)** | Self-hosted webhook router, retry queue & dead-letter vault |
| **[DocMelt](https://github.com/DaniasHerlambang/docmelt)** | Ultra-fast PDF/DOCX/XLSX/PPTX/HTML → clean LLM Markdown & RAG chunker |
| **[TokenValve](https://github.com/DaniasHerlambang/tokenvalve)** | Sub-millisecond OpenAI-compatible LLM proxy with failover, cache & budget caps |
| **[PulseBox](https://github.com/DaniasHerlambang/pulsebox)** | All-in-one VPS uptime monitor, structured logs & error tracker (<40 MB RAM) |
| **[ChatMux](https://github.com/DaniasHerlambang/chatmux)** | Omnichannel messaging gateway (WhatsApp, Telegram, Discord, Slack, Email) + MCP |

---

### License

MIT © 2026 [Danias Herlambang](https://github.com/DaniasHerlambang)
