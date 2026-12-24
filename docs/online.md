# 好友联机

两个客户端即可开局。每位玩家在自己电脑上运行游戏，或在同一台电脑上分别打开两个新标签页。所有人连接同一个房间服务。中继只处理房间、输入、校验和短时恢复记录，不提供游戏资源。

## 本机试跑

在本地准备好 [游戏页面和资源](../README.md#安装)。先用一个终端运行 `python tools/server.py`。另一个终端在项目根目录执行以下命令，推荐 Node.js 24，最低版本为 22。

```bash
npm ci --prefix relay --ignore-scripts --no-audit --no-fund
npm start --prefix relay
```

1. 打开[本地首页](http://127.0.0.1:18765/)，等资源挂载完成，点顶部 **联机**。全屏时入口在右下方。原游戏的联网入口也会打开同一个面板。
2. 房主填昵称、选版本并创建房间。点击房间号复制六位数字，把号码和服务地址分享给好友。新开标签页时用新网址，避免复制已有对局页的会话。
3. 队友在 **联机** 填入房间号并加入。网页会切换到房间版本，比较引擎及玩法数据的摘要。若提示不匹配，应核对构建和本地数据，重新加载后再加入。
4. 各自选角，房主选择玩法、地图或关卡、难度和输入缓冲。可以手动添加电脑并设置角色和阵营。更改房间规则后需重新准备。
5. **所有人** 点击准备，房主点开始。每个人都用自己页面的 1P 键位，默认 `WASD` 移动，`J / K / L` 攻、跳、防。右侧已选玩家显示本机角色和招式。对战时可通过顶部房间号返回面板，点击退出房间会结束本局。
6. 结算后回到准备区，可更换设置继续游戏。联机时单机练习、修改战局的快捷操作和版本切换会被锁定。离开房间后恢复。

| 玩法 | 规则 |
| --- | --- |
| 自由对战 | 2–4 名真人，至少两个阵营。2 对 2 时给 P1、P3 选红队，P2、P4 选蓝队。 |
| 合作闯关 | 全员同队，选择本版实际存在的起始关卡。剧情和下一关由本版数据决定。 |
| 生存挑战 | 全员同队。原版使用自带生存关，其他四版使用引擎生成的波次。 |

最多 8 个席位，其中电脑不超过 6 个，至少保留 2 名真人。参加游戏前请留出所需空位。关闭面板会保留房间，打开面板或标签页隐藏时本机不输入动作。非活动标签可能被浏览器降速，跨电脑游玩请保持游戏可见。

## 服务与跨设备连接

默认只在本机监听。跨设备时，每台电脑可继续在本机用 `127.0.0.1:18765` 打开自己的游戏。在房主所在机器将服务绑定到可访问的局域网地址，例如用 `HOST=192.168.1.20 node relay/server.mjs`。双方展开 **联机服务**，都填 `ws://192.168.1.20:18766/ws`。地址需换成真实主机地址。`127.0.0.1` 在每台机器上都指向自己。

| 服务 | 默认端口 | 用途 |
| --- | --- | --- |
| HTTP | 18766/TCP | `GET /healthz` 查看服务健康、房间与连接数，`/session` 收发事件 |
| WebSocket | 18766/TCP | `/ws` 是网页直接使用的双向连接 |
| TCP | 18767/TCP | UTF-8 JSON，每条消息一行 |
| UDP | 18768/UDP | IPv4 端点回送验证、有序交付、确认和重发，单包最多 1,232 字节 |

服务进程读 `HOST`、`PORT`、`TCP_PORT`、`UDP_PORT`。浏览器默认接受来自本机页面的连接，额外网页来源用 `ALLOWED_ORIGINS` 指定，多个完整来源用逗号分隔。HTTPS 页面应使用 WSS，默认指向同域 `/ws`。反向代理需转发 WebSocket Upgrade 并保持连接。浏览器的内容摘要功能需要本机安全上下文或 HTTPS。

可在项目根目录通过 Docker Compose 只启动中继。镜像内不包含站点和游戏数据。

```bash
docker compose -f relay/compose.yaml up -d --build --wait
curl -fsS http://127.0.0.1:18766/healthz
docker compose -f relay/compose.yaml down
```

Compose 发布地址默认 `127.0.0.1`，可用 `BIND_IP`、`WEB_PORT`、`TCP_PORT`、`UDP_PORT` 配置。原生 TCP、UDP 和明文 HTTP 适用于受信任网络。跨公网使用 TLS 反代或私有网络，按需开放端口。房间号是邀请凭据，不提供账号验证、公开匹配或防作弊保证。

### 从浏览器使用其他传输

浏览器通过 WebSocket 连接。要切换底层传输，在**玩家本机**运行下列转接命令之一，并把面板中的地址设置为 `ws://127.0.0.1:18769/ws`。转接只接受本机网页，改用远端中继时替换第一个地址。不同传输可以同房。

```bash
node relay/bridge.mjs udp 127.0.0.1 18768 18769
node relay/bridge.mjs tcp 127.0.0.1 18767 18769
node relay/bridge.mjs http 127.0.0.1 18766 18769
```

原生客户端可直接复用 [openLink](../relay/link.mjs)，在 `open` 事件后发送命令。构建 QA 产物（`python tools/build_engine.py --release --qa`）后，可参考 [混合协议测试](../relay/rooms.test.mjs) 和 [四端真实对局](../relay/qa-wasm.mjs) 验证跨传输一致性。

- HTTP 首次 `POST /session` 获取令牌。后续携带 `Authorization: Bearer <token>`，POST 发送 `{"ack":0,"commands":[]}`。按 `events` 中递增的 `id` 处理 `data`，下一次回传已连续接收的最大编号。最后 DELETE 释放会话。
- 协议版本 `v=1`。`create` 创建房间，`lookup` 查询版本，`join` 加入。收到 `seat` 后安全保存本次恢复票据。房间通过 `room` 广播角色、阵营与准备状态。`config`、`select`、`ready`、`start` 负责开局。`leave` 退出并等待 `left` 确认。
- 所有端收到 `prepare` 后使用统一种子、配置和席位初始化。提交 `check` 后等待 `go`。每个 `input` 携带对局、同步轮次、帧号及按键。中继集齐后按席位下发 `frame`。客户端只推进连续帧，每 60 帧和结算时核对摘要。不同步会回到准备区。

## 卡顿和重连

- 默认预送 3 帧输入，每帧约 33 毫秒。可按往返延迟从 1–8 帧中选择。缓冲越大，输入响应越慢，短时抖动越不容易让所有人停住。面板右上角显示本机往返延迟。
- 页面刷新或连接丢失时暂停对局，服务在检测到断开后为该席位保留 45 秒。同一标签页自动恢复，按已确认的输入记录快进，摘要一致后继续。输入历史最多 216,000 帧，约两小时。恢复票据只放在当前标签页的会话存储中，不要对外分享。
- 主动退出、超时、服务重启和摘要不一致均可能结束本局。房主退出后由下一席接任。服务重启会清空内存里的房间和记录，其他页面无法依靠房间号接管旧席位。
- 中继负责输入顺序，战斗逻辑在纯 Rust 客户端确定性执行（保留全部 `_lf2_web_online_*` 接口以完全兼容现有网页房间中继）。

## 确定性回滚联机（`lf2-net`）

除上述兼容房间中继外，纯 Rust 引擎已内置 `lf2-net` 零本地输入延迟 GGPO 确定性回滚联机（`<= 5 ms` 非链路开销、48 字节 8 帧冗余数据报可容忍连续 7 包丢包、8 帧回滚重算、完整保存世界状态的 16 帧快照环、`AudioRollbackTracker` 去重与 8 ms 余弦微淡出、以及 120/240Hz 子帧视觉插值与 >8 px 纠偏 2 帧平滑）：

- **64 位桌面端（直连 UDP 或轻量纯 Rust UDP 中继）**：
  - 启动轻量纯 Rust 中继：`lf2-desktop --net-relay 0.0.0.0:19999`
  - 房主开局：`lf2-desktop --assets dist --edition vanilla --net-host 0.0.0.0:19991 --net-connect <peer_ip>:19992`（或追加 `--net-relay <relay_ip>:19999 --net-room 1`）
  - 客机加入：`lf2-desktop --assets dist --edition vanilla --net-connect <host_ip>:19991`
- **网页端（WebRTC `RTCDataChannel` / `WebTransport`）**：
  - 通过 `Module.rollback.begin({ mode, map, diff, seed, localSlot, playerMask })` 启动回滚会话，调用 `Module.rollback.attachDataChannel(dc)`（配置 `{ ordered: false, maxRetransmits: 0 }`）或 `Module.rollback.attachWebTransport(wt)` 透传 48 字节不可靠数据报，用 `Module.rollback.stats()` 读取实时回滚深度、确认帧与不同步状态。

回滚对战最多 8 人，八个席位都由真人控制。双方必须使用同一版本的引擎：模拟规则或 `state_hash64` 的算法不同时，`desync` 会在首次对账时变为 `true`。
