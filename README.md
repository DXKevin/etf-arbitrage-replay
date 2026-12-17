# ETF Arbitrage Replay

ETF 申赎套利回放系统。

## 技术选型

后端采用 Rust，前端采用 TypeScript + React + Vite，已提供使用模拟数据的交互 demo。

## 当前结构

- `backend/src/data.rs`：基于 QuantStone Rust SDK 的薄封装。
- `backend/examples/read_pcf.rs`：日期范围与可选代码筛选示例。
- `backend/tests/data.rs`：请求范围、数据集路由与错误传递测试。

`DataReader` 提供 `pcf`、`basket` 和 `depth`，只选择对应数据集，其余直接交给 SDK。
调用方传入 `ReadOptions` 设置日期范围与筛选条件，不限制单证券或单日，不检查代码格式，空结果直接返回。
PCF 使用 `ts_code`（如 `510300.SH`），盘口使用 `symbol`（如 `510300`）；筛选语法沿用 SDK。
SDK 和服务端自身的查询规则仍然适用。

```rust
use etf_arbitrage_replay::data::{DataReader, Market, ReadOptions};

let reader = DataReader::new("http://127.0.0.1:5173/api/v1")?;
let options = ReadOptions::new().start("2026-12-01").end("2026-12-11");
let baskets = reader.basket(Market::Shanghai, &options)?;
```

这是回放研究代码，优先保持简单；没有实际需求前不增加资源限额、自动分批或防御性校验。

## 本地开发

当前 SDK 通过相邻仓库路径引用，目录布局须为：

```text
project/
├── etf-arbitrage-replay/
└── quantstone-data/sdk/rust/
```

需要支持 Rust 2024 edition 的工具链。当前 SDK 尚未作为独立发布依赖接入；仅克隆本仓库不能独立构建。

```bash
cargo test --workspace
QUANTSTONE_API_URL=http://127.0.0.1:5173/api/v1 \
  cargo run -p etf-arbitrage-replay --example read_pcf -- SH 2026-12-11 2026-12-11 510300.SH
```

服务地址必须通过环境变量显式传入；示例不自动加载 `.env`。

## 验证状态

- `cargo test --workspace`：1 项测试通过，覆盖沪深 8 条数据集路由、跨日范围、通配符筛选与错误传递。
- 真实服务验证：2026-12-11，510300.SH 返回 PCF 1 行、篮子 300 行；159919.SZ 返回 PCF 1 行、篮子 301 行。
- 盘口仅验证请求路由，尚未验证真实读取与大数据量性能。

## 数据管理

历史行情、申赎清单等本地数据放在 `data/`，回放产物放在 `outputs/`；均不提交到 Git。
账户凭据使用本地环境变量或 `.env` 文件，不提交到仓库。

## 真实数据面板

启动 Rust HTTP 接口（默认监听本机 5176），再启动前端：

```bash
QUANTSTONE_API_URL=http://127.0.0.1:5173/api/v1 cargo run -p etf-arbitrage-replay
cd frontend
npm ci
npm run dev
```

打开 `http://localhost:5174/`，默认进入真实数据模式。工作台移除侧栏和底部提示，桌面布局中列表与执行记录面板对齐至窗口底部，各面板内部滚动。
Vite 将 `/api` 转发至 Rust 接口。接口通过 QuantStone Rust SDK 读取 Arrow，再转成 JSON。
生产构建部署时也需配置同源 `/api` 反向代理。

- 基础信息读取当前快照，过滤已知上市日期晚于所选日期的证券；这不是完整的历史证券主表。
- 沪深 PCF 按披露日期读取，保留并分别展示 `ann_date` 与 `trade_date`；列表固定只显示所选披露日期有 PCF 清单的 ETF，支持代码和名称搜索。
- 选中 ETF 后右侧保留交易面板、申赎方向、单位数、执行记录区和盘口；尚未接入的真实估值与执行显示待就绪，提交按钮不可用。
- 点击交易面板的“ETF 详情”在独立标签页打开 `/?view=etf&code={code}&date={date}`，查看申赎清单、篮子和原始资料。入口不依赖服务器对子路径的 SPA 回退。详情支持直接访问和刷新，工作台的选中标的、参数及回放位置保持不变；篮子仅在详情页读取，沪深现金替代字段保留源值。
- 选择标的自动读取当日 ETF L2。顶部统一回放时钟支持定位、播放/暂停、倍速和前进一秒；切换标的保持时钟，切换日期重置至 09:30。按实际经过时间乘倍速推进，15:00 停止，午休保持自然时间推进。
- 盘口只显示不晚于时钟的最新快照；首条之前为空，数据空档保留最近一条并展示原时间。沪市按业务时间、深市按发送时间排序，同时间按源行号排序；未解析时间的记录不参与回放。盘口不再单独配置帧数或播放。
- 原始快照中的空值、零值、增量和未匹配记录不补齐，不生成假行情。行情量保留源值。
- 真实模式尚未接入成分股行情估值、现金替代结算及执行模型，净收益显示“待计算”，不使用模拟值填补。

接口：`GET /api/data/{dataset}/{read|coverage|describe}`。
`read` 接收 `start`、`end` 及任意 SDK 主键过滤参数，支持多日、多证券；没有添加单日/单证券限制。
当前界面按所选日期、所选标的请求篮子与盘口，仅是界面交互方式。

实测：510300.SH / 2025-11-13 返回 PCF 1 条、篮子 300 条、沪市盘口 5010 帧；
159919.SZ / 2026-01-05 返回 PCF 1 条、篮子 301 条、深市盘口 4894 帧。
这两个样本的 PCF 交易日期分别为前一交易日；未将其与当天实时 IOPV 混用。

## 模拟操作台

```bash
cd frontend
npm ci
npm run dev
```

原模拟操作台保留在 `http://localhost:5174/?view=demo`，真实工作台不再显示模拟入口。模拟操作台包括多 ETF 机会列表、申赎测算、人工执行、五档盘口，以及套利周期、委托成交、剩余持仓和事件日志。

- 所有标的共用回放时钟，支持播放、暂停、倍速和前进 3 秒。
- 申购：买入股票篮子 → 申购 ETF → 卖出 ETF；赎回：买入 ETF → 赎回股票 → 卖出股票篮子。
- 可逐步提交或整轮执行；委托在回放时间推进后成交。暂停后续步骤保留当前委托，停止自动提交下一步。
- 机会列表按一个申赎单位测算，详情按所选单位数测算；已实现收益只统计完成的周期。

界面未连接 Rust 后端。价格由确定性函数生成，篮子按聚合价值模拟，现金差额和费用固定，使用买一 / 卖一全量成交；盘口数量仅作展示。尚未模拟深度消耗、排队、部分成交、资金约束、现金替代和各类 ETF 的交易结算规则。
日期仅为演示标签；重置、切换日期或刷新会清空执行记录。当前是交互原型，不用于验证真实套利收益。

```bash
npm run build
```

构建产物位于 `frontend/dist/`。

验证：TypeScript 与生产构建通过。浏览器验证覆盖人工申购、整轮赎回、暂停后续步骤、持仓转换、成交记录、共用时钟及 ETF 搜索切换。
