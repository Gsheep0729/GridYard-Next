# GridYard-Next Web 门户端到端 UI 预览（`web-portal-ui-preview/`）

本目录是**完全独立**于 `m3a-https`、`b1-tauri-linux` 与 `ui-design-system-lab` 的局域网免安装 Web 门户预览原型。

## 1. 单一权威零重复复用

本预览不复制 Design Tokens 或组件源码，由检查脚本内嵌的本地白名单服务端安全映射：

- `/design/tokens.css` → `docs/design/tokens.css`
- `/kit/<name>.js` → `docs/phase0/workspace/prototypes/ui-design-system-lab/dist/components/<name>.js`（严格文件名白名单，拒绝任何路径穿越）

## 2. 编译与验证命令

```bash
# 1. 离线 TypeScript 7.0.2 严格类型检查与编译
node target/phase0/tool-installs/typescript/node_modules/typescript/bin/tsc \
  -p docs/phase0/workspace/prototypes/web-portal-ui-preview/tsconfig.json --noEmit
node target/phase0/tool-installs/typescript/node_modules/typescript/bin/tsc \
  -p docs/phase0/workspace/prototypes/web-portal-ui-preview/tsconfig.json

# 2. 纯 stdlib 自测 + Chrome CDP / Firefox 无头端到端验收
python3 -I docs/phase0/workspace/checks/verify_web_portal_preview.py --self-test
python3 -I docs/phase0/workspace/checks/verify_web_portal_preview.py \
  --root "$PWD" --output-dir target/phase0/t007-runs/portal-preview
```

## 3. 安全边界说明

- 仅绑定 `127.0.0.1:0` 随机回环端口，严格校验 `Host`、`Origin` 与 `Sec-Fetch-Site`。
- 零外部 URL、零 CDN、零新依赖（仅豁免 W3C SVG 命名空间字面量）。
- **预览限定提醒**：`/api/mock/meta` 下发的一次性 PIN 仅用于本机预览验证，生产环境绝不下发；真实自签 HTTPS 与安全硬化的服务端参考实现位于独立的 `m3a-https` 原型。
