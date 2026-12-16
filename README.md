# ETF Arbitrage Replay

ETF 申赎套利回放系统。

## 技术选型

后端采用 Rust，前端采用 TypeScript + React（尚未初始化）。

## 当前结构

- `backend/src/data.rs`：基于 QuantStone Rust SDK 的薄封装。
- `backend/examples/read_pcf.rs`：单只 ETF、单个交易日读取示例。
- `backend/tests/data.rs`：请求范围、数据集路由与错误传递测试。

`DataReader` 提供 `pcf`、`basket` 和 `depth`，调用时显式指定市场、六位证券代码及交易日期。
内部处理 PCF 的 `ts_code` 后缀和盘口的 `symbol` 过滤，返回 SDK 原始 Arrow Table。
空结果返回明确错误；不填零、不统一沪深字段、不自动选择披露版本或推断数据可见时间。
本层不会验证全部业务字段；按主键筛选的正确性依赖服务端契约。

SDK 为同步客户端，调用应放在后台工作线程。每次请求限定单证券、单日，但结果仍整体载入内存，尚未做 L2 容量测试。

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
  cargo run -p etf-arbitrage-replay --example read_pcf -- SH 510300 2026-12-11
```

服务地址必须通过环境变量显式传入；示例不自动加载 `.env`。

## 验证状态

- `cargo test --workspace`：2 项测试通过，覆盖沪深 8 条数据集路由、单日过滤、错误传递和无效代码拒绝。
- 真实服务验证：2026-12-11，510300.SH 返回 PCF 1 行、篮子 300 行；159919.SZ 返回 PCF 1 行、篮子 301 行。
- 盘口仅验证请求路由，尚未验证真实读取与大数据量性能。

## 数据管理

历史行情、申赎清单等本地数据放在 `data/`，回放产物放在 `outputs/`；均不提交到 Git。
账户凭据使用本地环境变量或 `.env` 文件，不提交到仓库。
