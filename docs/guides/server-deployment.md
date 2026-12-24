# `gridyard-server` 独立无头部署指南

`gridyard-server` 是 GridYard-Next 的独立校内协调目录与 **零落盘 E2E 盲中继** 服务（单二进制、无 GUI、无公网控制面）。本文档基于 `crates/gridyard-server/src/{config,main,tls}.rs` 的实际实现编写。

> **当前接线状态诚实说明**：`gridyard-server` MVP 服务端（分区目录、一次性票据、可选目录 PoP、TCP 与可选外层 WSS/TLS 1.3 盲转发、`SIGTERM` 有界停机）与 `gridyard-net` `T0`/`T2`/`T4` 已实现并通过 220 MiB 压测；但**桌面客户端尚未自动向 `gridyard-server` 协调目录注册/自动建链**（该接线按 `DEC-017`/`T3` 规划于后续阶段完成）。

---

## 1. 安全边界与零落盘原理

- **不终止内层 E2E TLS**：原始 TCP 腿与外层 `WSS` 腿携带的均为端点之间 `TLS 1.3 RFC 7250 RPK` 密文。服务端仅在可选 `--wss-bind` 启用外层 TLS 1.3，**从不持有端点身份私钥，也从不解密或落盘文件字节**。
- **留域约束**：默认 `require_lan_or_loopback = true`，仅接受回环、RFC 1918 私网、链路本地与 IPv6 ULA 地址。
- **零磁盘缓冲**：盲转发采用有界内存缓冲（默认 `64 KiB` / 方向），背压限流（默认 `32 MiB/s` / 方向）；实测 220 MiB 转发过程 `VmRSS` 增长约 `+0.16 MiB`、零普通数据文件描述符。
- **端点侧聊天禁令**：按 `DEC-016`，经中继禁聊由客户端端点执行（服务端仅见密文，不检查帧类型）。

---

## 2. 获取二进制

见 [build-and-packaging.md](build-and-packaging.md)：

```bash
./scripts/build_server_release.sh
# 默认产物：target/dist/linux/gridyard-server
./target/dist/linux/gridyard-server --help
```

---

## 3. CLI 参数与 JSON 配置项

CLI 解析规则：**先加载 `--config <path>` JSON 文件（上限 `256 KiB`），再由显式 CLI flag 覆写**；未知 JSON 字段或未知 flag 会被严格拒绝（`deny_unknown_fields`）。

### 3.1 CLI Flag 一览

| Flag | 对应 JSON 字段 | 默认值 | 说明 |
| :--- | :--- | :--- | :--- |
| `--config <path>` | — | 无 | JSON 配置文件路径（`≤ 256 KiB`） |
| `--bind <ip:port>` | `bind_addr` | `127.0.0.1:0` | 原始 TCP 协调与盲中继监听地址 |
| `--wss-bind <ip:port>` | `wss_bind_addr` | `null` | 可选 WS / WSS 监听地址（须与 `bind_addr` 不同） |
| `--tls-cert-der <path>` | `tls_cert_path` | `null` | 外层 WSS 证书（**实际同时支持 DER 与 `CERTIFICATE` PEM**，上限 `256 KiB`） |
| `--tls-key-der <path>` | `tls_key_path` | `null` | 外层 WSS 私钥（**实际同时支持 PKCS#8 DER 与 `PRIVATE KEY` PEM**，上限 `64 KiB`；须与证书同时配置且仅用于 WSS） |
| `--max-pairs <n>` | `max_pairs` | `64` | 并发待配对与活跃中继对上限（`> 0`） |
| `--max-connections <n>` | `max_connections` | `256` | 并发连接上限（含 TCP 与 WS/WSS，`>= 2`） |
| `--ticket-ttl-ms <ms>` | `ticket_ttl_ms` | `60000` | 一次性票据有效期（ms，`> 0`） |
| `--pending-idle-ms <ms>` | `pending_idle_ms` | `30000` | 首条腿到达后等待对端配对超时（ms，`> 0`） |
| `--sweep-period-ms <ms>` | `sweep_period_ms` | `200` | 过期票据/目录 TTL 清扫周期（ms，`> 0`） |
| `--forward-buffer-bytes <n>` | `forward_buffer_bytes` | `65536` | 单方向转发缓冲字节数（`1024..=4194304`） |
| `--bytes-per-sec <n>` | `forward_bytes_per_sec` | `33554432` | 单方向转发速率上限（字节/秒，默认 `32 MiB/s`） |
| `--max-partitions <n>` | `max_partitions` | `64` | 最大目录分区数（`> 0`） |
| `--max-peers-per-partition <n>` | `max_peers_per_partition` | `256` | 每分区最大在线节点数（`> 0`） |
| `--dir-ttl-ms <ms>` | `directory_ttl_ms` | `120000` | 目录节点注册有效期（ms，`> 0`） |
| `--drain-timeout-ms <ms>` | `drain_timeout_ms` | `5000` | 停机排空超时上限（ms，`> 0`） |
| `--require-directory-pop` | `require_directory_pop` | `false` | 启用目录请求节点公钥持有证明（PoP）与跨请求防重放校验 |
| `--directory-pop-max-skew-ms <ms>` | `directory_pop_max_skew_ms` | `30000` | PoP 时间戳允许的绝对偏差（ms；开启 PoP 时须 `> 0`） |

### 3.2 仅在 JSON 中可配的字段

| JSON 字段 | 默认值 | 说明 |
| :--- | :--- | :--- |
| `max_issued_tickets` | `8192` | 内存保留的未过期票据与墓碑上限（`>= 2`） |
| `preface_timeout_ms` | `5000` | `Coord` / `RelayJoin` 首帧读取与可选 WS 握手超时（ms，`> 0`） |
| `coord_rate_burst` | `16` | 协调请求令牌桶突发容量（`> 0`） |
| `coord_rate_per_sec` | `8` | 协调请求令牌桶每秒补充速率（`> 0`） |
| `partition_tokens` | `{}` | 分区准入共享令牌映射（分区名 `[A-Za-z0-9._-]` `1..=64 B`，令牌 `1..=256 B`，常量时间比对） |
| `require_lan_or_loopback` | `true` | 是否仅接受回环 / RFC 1918 / 链路本地 / ULA 地址 |

### 3.3 配置示例（`/etc/gridyard/server.json`）

```json
{
  "bind_addr": "10.20.0.10:9443",
  "wss_bind_addr": "10.20.0.10:8443",
  "tls_cert_path": "/etc/gridyard/wss-cert.pem",
  "tls_key_path": "/etc/gridyard/wss-key.pem",
  "max_pairs": 64,
  "max_connections": 256,
  "forward_buffer_bytes": 65536,
  "forward_bytes_per_sec": 33554432,
  "max_partitions": 64,
  "max_peers_per_partition": 256,
  "directory_ttl_ms": 120000,
  "drain_timeout_ms": 5000,
  "require_lan_or_loopback": true,
  "require_directory_pop": true,
  "directory_pop_max_skew_ms": 30000,
  "partition_tokens": {
    "lab-alpha": "replace-with-random-secret-token"
  }
}
```

> 建议对含 `partition_tokens` 与私钥的文件最小化授权：归属 `gridyard:gridyard` 时设 `chmod 0600`；若按下方示例由 `root:gridyard` 托管只读配置，设 `chmod 0640`。

---

## 4. `systemd` 部署示例

```bash
sudo useradd --system --no-create-home --shell /usr/sbin/nologin gridyard
sudo install -m 0755 target/dist/linux/gridyard-server /usr/local/bin/gridyard-server
sudo install -d -m 0750 -o root -g gridyard /etc/gridyard
sudo install -m 0640 -o root -g gridyard server.json /etc/gridyard/server.json
```

创建 `/etc/systemd/system/gridyard-server.service`：

```ini
[Unit]
Description=GridYard-Next headless LAN directory and blind relay server
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=gridyard
Group=gridyard
ExecStart=/usr/local/bin/gridyard-server --config /etc/gridyard/server.json
Restart=on-failure
RestartSec=3s
TimeoutStopSec=10s
KillSignal=SIGTERM
NoNewPrivileges=true
PrivateTmp=true
ProtectSystem=strict
ProtectHome=true
LimitNOFILE=4096

[Install]
WantedBy=multi-user.target
```

启用与查看日志：

```bash
sudo systemctl daemon-reload
sudo systemctl enable --now gridyard-server
sudo journalctl -u gridyard-server -f
```

> 日志写入 stderr，内置脱敏订阅者会自动遮蔽 `token`/`secret`/`private`/`password`/`pin`/`mac`/`ticket`/`sig`/`auth` 字段，并将单行安全截断至 `2048 B`。

---

## 5. 有界停机与常见运维排查

- **优雅停机**：收到 `SIGTERM` 或 `SIGINT` 后打印 `shutdown signal received, draining`，在 `drain_timeout_ms`（默认 `5000 ms`）内排空任务并输出 `shutdown complete`（退出码 `0`）。
- **端口绑定失败 / `tls_cert_path` 报错**：
  - `tls_cert_path` 与 `tls_key_path` 必须**成对配置**且同时配置 `wss_bind_addr`；原始 TCP 端口不终止 TLS。
  - 若使用 `443` 等特权端口，可改用反向代理/端口映射或为二进制授予 `CAP_NET_BIND_SERVICE`（`AmbientCapabilities=CAP_NET_BIND_SERVICE`）。
- **PoP 校验拒绝（`PermissionDenied`）**：检查服务端与客户端系统时钟偏差是否在 `directory_pop_max_skew_ms` 内（默认 `30 s`）；PoP 请求禁止重放。
- **连接被限流或容量拒收**：检查 `max_pairs`、`max_connections`、`coord_rate_burst`、`coord_rate_per_sec` 与 `max_peers_per_partition` 是否低于实际并发规模；默认配额参数将随 `OPEN-03` 校园实网摸底（`P0-A`）数据进一步校准。

相关阅读：[开发环境搭建](dev-setup.md) · [构建与打包](build-and-packaging.md) · [决策登记总表](../decisions/DECISION-REGISTER.md)
