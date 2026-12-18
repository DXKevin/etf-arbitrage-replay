//! Deterministic replay matching against displayed depth. No broker connection.
use crate::iopv::{millis, number, visit_options};
use axum::{Json, extract::State, http::StatusCode};
use quantstone_sdk::{QuantStoneClient, ReadOptions};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    sync::{Arc, Mutex, OnceLock},
};

#[path = "conversion.rs"]
mod conversion;
use conversion::Conversion;
#[path = "cycles.rs"]
mod cycles;
use cycles::{Cycle, CycleSpec, quoted_price};

#[path = "account.rs"]
mod account;
#[path = "requote.rs"]
mod requote;
#[path = "settlement.rs"]
mod settlement;

const SCALE: f64 = 1_000_000.;
fn price(v: f64) -> Option<u64> {
    (v.is_finite() && v > 0.)
        .then(|| (v * SCALE).round() as u64)
        .filter(|v| *v > 0)
}
fn amount(v: u128) -> f64 {
    v as f64 / SCALE
}
fn continuous(t: u32) -> bool {
    (34_200_000..41_400_000).contains(&t) || (46_800_000..54_000_000).contains(&t)
}
fn string<'a>(v: &'a Value, key: &str) -> Result<&'a str, String> {
    v[key]
        .as_str()
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("缺少 {key}"))
}
fn integer(v: &Value, key: &str) -> Result<u64, String> {
    number(v, key)
        .filter(|n| *n > 0. && n.fract() == 0.)
        .map(|n| n as u64)
        .ok_or_else(|| format!("{key} 应为正整数"))
}

#[derive(Clone, Copy, Default)]
struct Level {
    price: u64,
    quantity: u64,
}
#[derive(Clone)]
struct Frame {
    time: u32,
    sequence: u64,
    last: Option<u64>,
    bids: [Level; 10],
    asks: [Level; 10],
}
#[derive(Clone, Default)]
struct Market {
    frames: Vec<Frame>,
    error: Option<String>,
}
impl Market {
    fn at(&self, time: u32) -> Option<usize> {
        self.frames
            .partition_point(|f| f.time <= time)
            .checked_sub(1)
    }
    fn load(chunk: &crate::replay_buffer::Chunk, code: &str, asset: &str) -> Self {
        let mut market = Self::default();
        let result = (|| -> Result<(), String> {
            let (symbol, exchange) = code.split_once('.').ok_or("证券代码格式错误")?;
            if !["SH", "SZ"].contains(&exchange) {
                return Err("该市场盘口尚未接入".into());
            }
            let mut fields = vec![
                "snapshot_time".to_string(),
                "send_time".into(),
                "source_row_no".into(),
                "base_source_row_no".into(),
                "last_px".into(),
            ];
            for side in ["bid", "offer"] {
                for n in 1..=10 {
                    fields.push(format!("{side}_price_{n}"));
                    fields.push(format!(
                        "{side}_{}_{}",
                        if exchange == "SH" { "order_qty" } else { "qty" },
                        n
                    ));
                }
            }
            crate::replay_buffer::visit_symbol(
                chunk,
                &format!("zhongtai.cn.{asset}.l2_depth.{}", exchange.to_lowercase()),
                &fields.iter().map(String::as_str).collect::<Vec<_>>(),
                symbol,
                |row| {
                    let Some(time) = millis(&row) else {
                        return;
                    };
                    let levels = |side: &str| {
                        std::array::from_fn(|i| {
                            let px =
                                number(&row, &format!("{side}_price_{}", i + 1)).and_then(price);
                            let qty = number(
                                &row,
                                &format!(
                                    "{side}_{}_{}",
                                    if exchange == "SH" { "order_qty" } else { "qty" },
                                    i + 1
                                ),
                            );
                            Level {
                                price: px.unwrap_or(0),
                                quantity: qty.filter(|q| *q > 0. && q.fract() == 0.).unwrap_or(0.)
                                    as u64,
                            }
                        })
                    };
                    market.frames.push(Frame {
                        time,
                        sequence: number(&row, "source_row_no")
                            .or_else(|| number(&row, "base_source_row_no"))
                            .unwrap_or(0.) as u64,
                        last: number(&row, "last_px").and_then(price),
                        bids: levels("bid"),
                        asks: levels("offer"),
                    });
                },
            )?;
            Ok(())
        })();
        if let Err(e) = result {
            market.frames.clear();
            market.error = Some(e);
        }
        market.frames.sort_by_key(|f| (f.time, f.sequence));
        market
    }
}

type MarketSlots = Mutex<HashMap<String, Arc<Mutex<(u32, Arc<Market>)>>>>;
static MARKET_CACHE: OnceLock<MarketSlots> = OnceLock::new();
fn cached_market(
    base: &str,
    date: &str,
    code: &str,
    asset: &str,
    time: u32,
) -> Result<Arc<Market>, String> {
    let chunks = crate::replay_buffer::chunks(base, date, time)?;
    let slot = MARKET_CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .entry(format!("{base}/{date}/{asset}/{code}"))
        .or_default()
        .clone();
    let mut state = slot.lock().unwrap();
    for chunk in chunks
        .iter()
        .filter(|c| c.end > state.0)
        .cloned()
        .collect::<Vec<_>>()
    {
        let next = Market::load(&chunk, code, asset);
        let current = Arc::make_mut(&mut state.1);
        current.frames.extend(next.frames);
        current.error = next.error;
        state.0 = chunk.end;
    }
    Ok(state.1.clone())
}
pub async fn depth_query(
    State(base): State<String>,
    axum::extract::Query(params): axum::extract::Query<HashMap<String, String>>,
) -> crate::ApiResult {
    let result = tokio::task::spawn_blocking(move || -> Result<Value, String> {
        let date = params.get("date").ok_or("缺少日期")?;
        let code = params.get("code").ok_or("缺少代码")?;
        let time = params
            .get("time")
            .and_then(|t| t.parse::<u32>().ok())
            .filter(|t| *t <= 54_000_000)
            .ok_or("无效回放时间")?;
        let market = cached_market(&base, date, code, "etf", time)?;
        if let Some(error) = &market.error {
            return Err(error.clone());
        }
        let row = market.at(time).map(|i| {
            let frame = &market.frames[i];
            let mut row = json!({"time":frame.time,"last_px":frame.last.map(|p|p as f64/SCALE)});
            for (side, levels) in [("bid", frame.bids), ("offer", frame.asks)] {
                for (i, level) in levels.iter().enumerate() {
                    row[format!("{side}_price_{}", i + 1)] =
                        json!((level.price > 0).then_some(level.price as f64 / SCALE));
                    row[format!("{side}_qty_{}", i + 1)] = json!(level.quantity);
                    row[format!("{side}_order_qty_{}", i + 1)] = json!(level.quantity);
                }
            }
            row
        });
        Ok(json!({"code":code,"date":date,"row":row}))
    })
    .await
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({"error":e.to_string()})),
        )
    })?;
    result
        .map(Json)
        .map_err(|e| (StatusCode::BAD_GATEWAY, Json(json!({"error":e}))))
}

#[derive(Clone)]
struct Spec {
    id: u64,
    batch: u64,
    etf: String,
    code: String,
    asset: String,
    buy: bool,
    quantity: u64,
    limit: Option<u64>,
    error: Option<String>,
    rule: Value,
}
struct Order {
    spec: Spec,
    time: u32,
    filled: u64,
    amount: u128,
    retry_at: Option<u32>,
    requeues: u64,
    status: &'static str,
    reason: String,
}
impl Order {
    fn active(&self) -> bool {
        matches!(self.status, "挂单" | "部分成交" | "等待报价")
    }
}
struct Fill {
    order: u64,
    code: String,
    buy: bool,
    time: u32,
    snapshot_time: u32,
    sequence: u64,
    price: u64,
    quantity: u64,
    level: usize,
}
#[derive(Clone)]
enum Action {
    PostClose(settlement::PostClose),
    Automation(Option<cycles::Automation>),
    Submit(Vec<Spec>),
    Cancel(u64),
    Convert(Conversion),
    StartCycle(CycleSpec),
    StopCycle(u64),
}
#[derive(Clone)]
struct Command {
    time: u32,
    action: Action,
}
#[derive(Default)]
struct Runtime {
    automation: Option<cycles::Automation>,
    settlements: Vec<settlement::Settlement>,
    capital: account::Capital,
    last_prices: HashMap<String, u64>,
    orders: Vec<Order>,
    fills: Vec<Fill>,
    positions: BTreeMap<String, u64>,
    books: HashMap<String, (usize, Frame)>,
    logs: Vec<Value>,
    conversions: Vec<Value>,
    cycles: Vec<Cycle>,
    spent: u128,
    received: u128,
}
impl Runtime {
    fn frozen(&self, code: &str) -> u64 {
        self.orders
            .iter()
            .filter(|o| !o.spec.buy && o.spec.code == code && o.active())
            .map(|o| o.spec.quantity - o.filled)
            .sum()
    }
    fn available(&self, code: &str) -> u64 {
        self.positions
            .get(code)
            .copied()
            .unwrap_or(0)
            .saturating_sub(self.frozen(code))
    }
    fn match_code(&mut self, code: &str, time: u32) {
        let mut available_cash = self.available_cash();
        let Some((_, book)) = self.books.get_mut(code) else {
            return;
        };
        if !continuous(time) || !continuous(book.time) {
            return;
        }
        // Submission order is the FIFO tie-breaker for our simulated orders.
        for order in self
            .orders
            .iter_mut()
            .filter(|o| o.spec.code == code && o.active())
        {
            if order.spec.limit.is_none() {
                order.spec.limit = quoted_price(Some(book), &order.spec.rule);
                if order.spec.limit.is_none() {
                    continue;
                }
                if order.spec.buy {
                    let reserve = order.spec.limit.unwrap() as u128
                        * (order.spec.quantity - order.filled) as u128;
                    if reserve > available_cash {
                        order.status = "已拒绝";
                        order.reason = "可用资金不足".into();
                        self.logs.push(json!({"time":time,"message":format!("委托 {} 已拒绝：可用资金不足", order.spec.id)}));
                        continue;
                    }
                    available_cash -= reserve;
                }
                order.status = "挂单";
                order.retry_at = requote::deadline(time);
            }
            let previously_filled = order.filled;
            let levels = if order.spec.buy {
                &mut book.asks
            } else {
                &mut book.bids
            };
            let mut indices: Vec<_> = (0..10)
                .filter(|i| levels[*i].price > 0 && levels[*i].quantity > 0)
                .collect();
            indices.sort_by_key(|i| {
                if order.spec.buy {
                    levels[*i].price
                } else {
                    u64::MAX - levels[*i].price
                }
            });
            for i in indices {
                let level = &mut levels[i];
                let limit = order.spec.limit.unwrap();
                if (order.spec.buy && level.price > limit)
                    || (!order.spec.buy && level.price < limit)
                {
                    break;
                }
                let quantity = (order.spec.quantity - order.filled).min(level.quantity);
                if quantity == 0 {
                    break;
                }
                let value = level.price as u128 * quantity as u128;
                order.filled += quantity;
                order.retry_at = if order.filled < order.spec.quantity {
                    requote::deadline(time)
                } else {
                    None
                };
                order.amount += value;
                level.quantity -= quantity;
                let position = self.positions.entry(code.into()).or_default();
                if order.spec.buy {
                    *position += quantity;
                    self.spent += value;
                    available_cash += (limit - level.price) as u128 * quantity as u128;
                } else {
                    *position -= quantity;
                    self.received += value;
                    available_cash += value;
                }
                self.fills.push(Fill {
                    order: order.spec.id,
                    code: code.into(),
                    buy: order.spec.buy,
                    time,
                    snapshot_time: book.time,
                    sequence: book.sequence,
                    price: level.price,
                    quantity,
                    level: i + 1,
                });
                order.status = if order.filled == order.spec.quantity {
                    "已成交"
                } else {
                    "部分成交"
                };
            }
            if order.filled > previously_filled {
                self.logs.push(json!({"time":time,"message":format!("委托 {} 成交 {} 股/份，累计 {}/{}，{}",order.spec.id,order.filled-previously_filled,order.filled,order.spec.quantity,order.status)}));
            }
        }
    }
    fn apply(&mut self, command: &Command) {
        match &command.action {
            Action::PostClose(data) => self.post_close(data, command.time),
            Action::Automation(value) => {
                self.automation = value.clone();
                if let Some(auto) = self.automation.as_mut() {
                    auto.enabled_at = command.time;
                }
            }
            Action::Submit(specs) => {
                for spec in specs {
                    let reason = spec
                        .error
                        .clone()
                        .or_else(|| {
                            (!spec.buy && self.available(&spec.code) < spec.quantity)
                                .then(|| "可用持仓不足".into())
                        })
                        .or_else(|| {
                            (spec.buy
                                && spec.limit.is_some_and(|limit| {
                                    limit as u128 * spec.quantity as u128 > self.available_cash()
                                }))
                            .then(|| "可用资金不足".into())
                        });
                    let status = if reason.is_some() {
                        "已拒绝"
                    } else if spec.limit.is_none() {
                        "等待报价"
                    } else {
                        "挂单"
                    };
                    self.logs.push(json!({"time":command.time,"message":format!("委托 {} {} {} {} 股/份：{}{}",spec.id,spec.code,if spec.buy {"买入"}else{"卖出"},spec.quantity,status,reason.as_ref().map(|r|format!("，{r}")).unwrap_or_default())}));
                    self.orders.push(Order {
                        spec: spec.clone(),
                        time: command.time,
                        filled: 0,
                        amount: 0,
                        retry_at: if status == "挂单" {
                            requote::deadline(command.time)
                        } else {
                            None
                        },
                        requeues: 0,
                        status,
                        reason: reason.unwrap_or_default(),
                    });
                    self.match_code(&spec.code, command.time);
                }
            }
            Action::StartCycle(spec) => {
                self.cycles.push(Cycle::new(spec.clone(), command.time));
                self.apply(&Command {
                    time: command.time,
                    action: Action::Submit(spec.first.clone()),
                });
            }
            Action::StopCycle(id) => self.stop_cycle(
                *id,
                command.time,
                "已停止",
                "已撤销未成交部分，保留已成交持仓",
            ),
            Action::Convert(spec) => self.convert(spec, command.time),
            Action::Cancel(id) => {
                if let Some(order) = self
                    .orders
                    .iter_mut()
                    .find(|o| o.spec.id == *id && o.active())
                {
                    order.status = "已撤单";
                    self.logs.push(json!({"time":command.time,"message":format!("委托 {id} 撤单，撤销 {} 股/份",order.spec.quantity-order.filled)}));
                }
            }
        }
    }
    fn view(&self, time: u32) -> Value {
        self.view_from(time, 0, 0, 0, true)
    }
    fn view_from(
        &self,
        time: u32,
        fill_start: usize,
        log_start: usize,
        conversion_start: usize,
        include_orders: bool,
    ) -> Value {
        let retried: HashSet<u64> = self
            .orders
            .iter()
            .filter_map(|o| o.spec.rule["retry_of"].as_u64())
            .collect();
        let cycle_unfinished = self.cycle_unfinished();
        let orders: Vec<_> = self.orders.iter().rev().filter(|_| include_orders).map(|o| json!({"id":o.spec.id,"batch":o.spec.batch,"etf":o.spec.etf,"code":o.spec.code,"asset":o.spec.asset,"side":if o.spec.buy {"买入"}else{"卖出"},"time":o.time,
            "quantity":o.spec.quantity,"filled":o.filled,"remaining":o.spec.quantity-o.filled,"requeues":o.requeues,"limit":o.spec.limit.map(|p|p as f64/SCALE),"average":(o.filled>0).then(||amount(o.amount)/o.filled as f64),"amount":amount(o.amount),"status":o.status,"reason":o.reason,"cancelable":o.active(),"retryable":matches!(o.status,"已拒绝"|"已撤单") && !cycle_unfinished && !retried.contains(&o.spec.id)})).collect();
        let fills: Vec<_> = self.fills.iter().enumerate().skip(fill_start).rev().map(|(i,f)|json!({"id":i+1,"order":f.order,"code":f.code,"side":if f.buy {"买入"}else{"卖出"},"time":f.time,"snapshot_time":f.snapshot_time,"source_sequence":f.sequence,"price":f.price as f64/SCALE,"quantity":f.quantity,"amount":amount(f.price as u128*f.quantity as u128),"level":f.level})).collect();
        let mut frozen = HashMap::<&str, u64>::new();
        for o in self.orders.iter().filter(|o| !o.spec.buy && o.active()) {
            *frozen.entry(&o.spec.code).or_default() += o.spec.quantity - o.filled;
        }
        let positions: Vec<_> = self.positions.iter().filter(|(_,q)|**q>0).map(|(code,qty)|json!({"code":code,"quantity":qty,"frozen":frozen.get(code.as_str()).copied().unwrap_or(0),"available":qty.saturating_sub(frozen.get(code.as_str()).copied().unwrap_or(0))})).collect();
        json!({"automation":self.automation.as_ref().map(|a|a.view()),"account":self.account_view(),"time":time,"orders":orders,"fills":fills,"cycles":self.cycles.iter().rev().map(|c|c.view()).collect::<Vec<_>>(),"conversions":self.conversions.iter().skip(conversion_start).rev().collect::<Vec<_>>(),"positions":positions,"logs":self.logs.iter().skip(log_start).rev().collect::<Vec<_>>(),"spent":amount(self.spent),"received":amount(self.received),"cash_flow":amount(self.received)-amount(self.spent)})
    }
}

#[derive(Default)]
struct Session {
    pnl: BTreeMap<u32, Option<f64>>,
    revision: u64,
    opening: Option<settlement::Opening>,
    runtime: Runtime,
    markets: HashMap<String, Arc<Market>>,
    streaming_markets: HashSet<String>,
    commands: Vec<Command>,
    cursor: usize,
    clock: u32,
    started: bool,
    next_id: u64,
    next_batch: u64,
    requests: HashSet<String>,
    plans: HashMap<String, Plan>,
}
impl Session {
    fn close_settlement_status(&self) -> Option<&'static str> {
        if !self.commands[..self.cursor]
            .iter()
            .any(|c| matches!(c.action, Action::PostClose(_)))
        {
            return None;
        }
        Some(
            if self.runtime.settlements.iter().any(|s| !s.is_settled())
                || self
                    .runtime
                    .conversions
                    .iter()
                    .any(|c| c["status"] == "已完成" && c["component_status"] != "已结算")
            {
                "待结算"
            } else {
                "已结算"
            },
        )
    }
    fn auto_close(&mut self, base: &str) {
        self.auto_close_with(|runtime| settlement::PostClose::load(base, runtime));
    }
    fn auto_close_with(&mut self, load: impl FnOnce(&Runtime) -> settlement::PostClose) {
        if self.clock < 54_000_000 || self.close_settlement_status().is_some() {
            return;
        }
        if self.runtime.automation.is_some() {
            self.append(Action::Automation(None));
        }
        let cycles: Vec<_> = self
            .runtime
            .cycles
            .iter()
            .filter(|c| c.active())
            .map(|c| c.spec.id)
            .collect();
        for id in cycles {
            self.append(Action::StopCycle(id));
        }
        let orders: Vec<_> = self
            .runtime
            .orders
            .iter()
            .filter(|o| o.active())
            .map(|o| o.spec.id)
            .collect();
        for id in orders {
            self.append(Action::Cancel(id));
        }
        let data = load(&self.runtime);
        self.append(Action::PostClose(data));
        self.revision += 1;
        // Replace only the closing point; all intraday values remain as observed then.
        self.pnl.insert(54_000_000, self.pnl_value());
    }
    fn view(&self) -> Value {
        let mut result = self.runtime.view(self.clock);
        result["account"]["configurable"] =
            json!(self.commands.is_empty() && self.opening.is_none());
        result["pnl_series"] = self.pnl_view();
        result["close_settlement_status"] = json!(self.close_settlement_status());
        result
    }
    fn order_signature(&self) -> String {
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        self.runtime.cycle_unfinished().hash(&mut hash);
        for o in &self.runtime.orders {
            (
                o.spec.id,
                o.spec.batch,
                o.time,
                o.filled,
                o.amount,
                o.requeues,
                o.spec.limit,
                o.spec.quantity,
                o.status,
                &o.reason,
                o.spec.rule["retry_of"].as_u64(),
            )
                .hash(&mut hash);
        }
        format!("{:x}", hash.finish())
    }
    fn response(&self, body: &Value) -> Value {
        if body.get("history").is_none() {
            return self.view();
        }
        let h = &body["history"];
        let lengths = [
            self.runtime.fills.len(),
            self.runtime.logs.len(),
            self.runtime.conversions.len(),
        ];
        let starts = ["fills", "logs", "conversions"].map(|k| h[k].as_u64().unwrap_or(0) as usize);
        let append = h["revision"].as_u64() == Some(self.revision)
            && h["time"].as_u64().is_some_and(|t| t <= self.clock as u64)
            && starts.iter().zip(lengths).all(|(a, b)| *a <= b);
        let order_signature = self.order_signature();
        let keep_orders = append && h["orders"].as_str() == Some(order_signature.as_str());
        let mut result = if append {
            self.runtime
                .view_from(self.clock, starts[0], starts[1], starts[2], !keep_orders)
        } else {
            self.runtime.view(self.clock)
        };
        result["account"]["configurable"] =
            json!(self.commands.is_empty() && self.opening.is_none());
        result["pnl_series"] = self.pnl_view();
        result["close_settlement_status"] = json!(self.close_settlement_status());
        result["history_mode"] = json!(if append { "append" } else { "replace" });
        result["history_revision"] = json!(self.revision);
        result["orders_signature"] = json!(order_signature);
        result["orders_unchanged"] = json!(keep_orders);
        result
    }
    fn pnl_value(&self) -> Option<f64> {
        let baseline = self
            .opening
            .as_ref()
            .map(|o| o.equity())
            .unwrap_or(Some(amount(self.runtime.capital.0)));
        self.runtime
            .equity()
            .zip(baseline)
            .map(|(v, start)| v - start)
    }
    fn pnl_view(&self) -> Value {
        let mut points: Vec<_> = self
            .pnl
            .iter()
            .filter(|(t, _)| **t <= self.clock)
            .map(|(time, pnl)| json!({"time":time,"pnl":pnl}))
            .collect();
        if points.last().is_some_and(|p| p["time"] == self.clock) {
            points.pop();
        }
        points.push(json!({"time":self.clock,"pnl":self.pnl_value()}));
        json!(points)
    }
    fn advance(&mut self, target: u32) {
        if target < self.clock {
            self.pnl.clear();
            self.revision += 1;
            let capital = self.runtime.capital;
            self.runtime = self
                .opening
                .as_ref()
                .map(|o| o.runtime())
                .unwrap_or_else(|| Runtime {
                    capital,
                    ..Default::default()
                });
            self.cursor = 0;
            self.started = false;
        }
        // Include every intervening snapshot, even when the UI skips seconds at high speed.
        let mut events: Vec<(u32, u8, String, usize)> = vec![];
        for (code, market) in &self.markets {
            let start = if self.started {
                market.frames.partition_point(|f| f.time <= self.clock)
            } else {
                0
            };
            let end = market.frames.partition_point(|f| f.time <= target);
            for i in start..end {
                events.push((market.frames[i].time, 0, code.clone(), i));
            }
        }
        for i in self.cursor..self.commands.len() {
            let c = &self.commands[i];
            if c.time > target {
                break;
            }
            events.push((c.time, 2, String::new(), i));
        }
        // Fixed minute boundaries give the same curve when jumping or playing frame by frame.
        for time in (34_200_000..=41_400_000)
            .step_by(60_000)
            .chain((46_800_000..=54_000_000).step_by(60_000))
        {
            if time <= target && (!self.started || time > self.clock) {
                events.push((time, 3, String::new(), 0));
            }
        }
        if self.runtime.automation.is_some()
            || self
                .commands
                .iter()
                .any(|c| matches!(c.action, Action::Automation(Some(_))))
        {
            for time in (34_200_000..54_000_000).step_by(1000) {
                if continuous(time) && time <= target && (!self.started || time > self.clock) {
                    events.push((time, 1, String::new(), 0));
                }
            }
        }
        events.sort();
        let mut events = events.into_iter().peekable();
        while let Some((time, kind, code, i)) = events.next() {
            self.runtime.run_requotes(time, false);
            if kind == 0 {
                if let Some(price) = self.markets[&code].frames[i].last {
                    self.runtime.last_prices.insert(code.clone(), price);
                }
                self.runtime
                    .books
                    .insert(code.clone(), (i, self.markets[&code].frames[i].clone()));
                self.runtime.match_code(&code, time);
            } else if kind == 2 {
                // Live requests advance through this instant before appending their command.
                self.runtime.run_requotes(time, true);
                self.runtime.apply(&self.commands[i]);
                self.cursor = i + 1;
            }
            self.runtime.tick_cycles(time);
            // All snapshots at the deadline arrive before repricing.
            if events.peek().is_none_or(|next| next.0 != time) {
                self.runtime.run_requotes(time, true);
            }
            if kind == 1 {
                // Automation observes all quotes and due requotes before user commands at this instant.
                self.runtime.run_requotes(time, true);
                self.runtime.tick_automation(time);
            }
            if kind == 3 {
                self.pnl.insert(time, self.pnl_value());
            }
        }
        self.runtime.run_requotes(target, true);
        self.clock = target;
        self.started = true;
    }
    fn append(&mut self, action: Action) {
        // A new action after a rewind creates a new branch, discarding future commands.
        if self.cursor < self.commands.len() {
            self.revision += 1;
        }
        self.commands.truncate(self.cursor);
        let command = Command {
            time: self.clock,
            action,
        };
        self.runtime.apply(&command);
        self.runtime.tick_cycles(self.clock);
        self.commands.push(command);
        self.cursor += 1;
        if self.clock % 60_000 == 0 {
            self.pnl.insert(self.clock, self.pnl_value());
        }
    }
    fn load_market(&mut self, base: &str, date: &str, code: &str, asset: &str) {
        if self.markets.contains_key(code) {
            return;
        }
        self.streaming_markets.insert(code.into());
        let market = cached_market(base, date, code, asset, self.clock.min(54_000_000))
            .unwrap_or_else(|error| {
                Arc::new(Market {
                    error: Some(error),
                    ..Default::default()
                })
            });
        if let Some(i) = market.at(self.clock) {
            if let Some(price) = market.frames[..=i].iter().rev().find_map(|f| f.last) {
                self.runtime.last_prices.insert(code.into(), price);
            }
            self.runtime
                .books
                .insert(code.into(), (i, market.frames[i].clone()));
        }
        self.markets.insert(code.into(), market);
    }
    fn refresh_markets(&mut self, base: &str, date: &str, time: u32) -> Result<(), String> {
        let codes: Vec<_> = self.streaming_markets.iter().cloned().collect();
        for code in codes {
            let asset = if code.starts_with('5') || code.starts_with("15") {
                "etf"
            } else {
                "stock"
            };
            self.markets
                .insert(code.clone(), cached_market(base, date, &code, asset, time)?);
        }
        Ok(())
    }
}

#[derive(Clone, Default)]
struct Plan {
    unit: u64,
    stocks: Vec<(String, u64)>,
    pcf: Value,
    basket: Vec<Value>,
}
fn load_plan(base: &str, date: &str, code: &str) -> Result<Plan, String> {
    let market = match code.rsplit('.').next() {
        Some("SH") => "sh",
        Some("SZ") => "sz",
        _ => return Err("不支持的 ETF 市场".into()),
    };
    let client = QuantStoneClient::new(base).map_err(|e| e.to_string())?;
    let options = ReadOptions::new()
        .start(date)
        .end(date)
        .filter("ts_code", code);
    let mut pcf = Value::Null;
    visit_options(
        &client,
        &format!("tushare.cn.etf.etf_bs_{market}_detail"),
        &options,
        &[
            "ann_date",
            "trade_date",
            "creation_redemption_unit",
            "creation_redemption",
            "estimated_cash_component",
            "creation_limit",
            "redemption_limit",
        ],
        |r| {
            if r["ann_date"].as_str() == Some(date)
                && (pcf.is_null() || r["trade_date"].as_str() >= pcf["trade_date"].as_str())
            {
                pcf = r;
            }
        },
    )?;
    let unit = integer(&pcf, "creation_redemption_unit")?;
    let mut stocks = BTreeMap::new();
    let mut basket = vec![];
    let mut invalid = None;
    visit_options(
        &client,
        &format!("tushare.cn.etf.etf_{market}_cons"),
        &options,
        &[
            "con_code",
            "trade_date",
            "qty",
            "sub_flag",
            "sca",
            "sub_cc",
            "red_cc",
            "cpr",
            "rdr",
        ],
        |r| {
            if r["trade_date"].as_str() != Some(date) {
                return;
            }
            basket.push(r.clone());
            let flag = r["sub_flag"].as_str().unwrap_or("");
            if flag.ends_with("必须") || flag.ends_with("退补") || number(&r, "qty") == Some(0.)
            {
                return;
            }
            if !["允许", "禁止", "退补", "深市或京市退补", "港市退补"].contains(&flag)
            {
                invalid = Some("篮子含未支持的现金替代标志".into());
                return;
            }
            match (string(&r, "con_code"), integer(&r, "qty")) {
                (Ok(code), Ok(qty)) => {
                    *stocks.entry(code.to_owned()).or_insert(0_u64) += qty;
                }
                _ => invalid = Some("篮子证券或数量缺失".into()),
            }
        },
    )?;
    if let Some(e) = invalid {
        return Err(e);
    }
    crate::replay_buffer::with_day(base, date, 34_200_000, |day| {
        for row in &mut basket {
            let code = row["con_code"].as_str().unwrap_or("").to_owned();
            row["up_limit"] = json!(day.upper_limit(&code));
            row["suspended"] = json!(day.is_suspended(&code));
            row["suspended_reference"] = json!(day.suspension_reference(&code));
        }
        Ok(())
    })?;
    if basket.iter().any(|r| {
        r["sub_flag"]
            .as_str()
            .is_some_and(|f| f.ends_with("退补") || f == "允许")
    }) {
        pcf["settlement_date"] = json!(settlement::due_date(base, date)?);
    }
    Ok(Plan {
        unit,
        stocks: stocks.into_iter().collect(),
        pcf,
        basket,
    })
}

type Sessions = Mutex<HashMap<String, Arc<Mutex<Session>>>>;
static SESSIONS: OnceLock<Sessions> = OnceLock::new();
pub async fn query(State(base): State<String>, Json(body): Json<Value>) -> crate::ApiResult {
    let result = tokio::task::spawn_blocking(move || handle(&base, body))
        .await
        .map_err(|e| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                Json(json!({"error":e.to_string()})),
            )
        })?;
    result
        .map(Json)
        .map_err(|e| (StatusCode::BAD_REQUEST, Json(json!({"error":e}))))
}
fn handle(base: &str, body: Value) -> Result<Value, String> {
    let session = string(&body, "session")?;
    let date = string(&body, "date")?;
    let action = string(&body, "action")?;
    let time = body["time"]
        .as_u64()
        .filter(|t| *t < 86_400_000)
        .ok_or("无效回放时间")? as u32;
    let account_lock = settlement::account_lock(&format!("{base}/{session}"));
    let _account_guard = account_lock.lock().unwrap();
    let opening = settlement::opening(base, session, date)?;
    let key = format!("{base}/{session}/{date}");
    let slot = SESSIONS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .entry(key)
        .or_default()
        .clone();
    let mut s = slot.lock().unwrap();
    if s.opening != opening {
        s.pnl.clear();
        s.revision += 1;
        s.runtime = opening
            .as_ref()
            .map(|o| o.runtime())
            .unwrap_or_else(|| Runtime {
                capital: s.runtime.capital,
                ..Default::default()
            });
        s.opening = opening;
        s.cursor = 0;
        s.clock = 0;
        s.started = false;
        let holdings: Vec<_> = s
            .runtime
            .positions
            .iter()
            .filter(|(_, q)| **q > 0)
            .map(|(c, _)| c.clone())
            .collect();
        for code in holdings {
            let asset = if code.starts_with("5") || code.starts_with("15") {
                "etf"
            } else {
                "stock"
            };
            s.load_market(base, date, &code, asset);
        }
    }
    if time < s.clock {
        s.pnl.clear();
        s.revision += 1;
        s.runtime = s
            .opening
            .as_ref()
            .map(|o| o.runtime())
            .unwrap_or_else(|| Runtime {
                capital: s.runtime.capital,
                ..Default::default()
            });
        s.cursor = 0;
        s.clock = 0;
        s.started = false;
    }
    s.refresh_markets(base, date, time)?;
    s.runtime.settle(base, date, 0);
    s.advance(time);
    s.runtime.settle(base, date, time);
    if action != "advance" {
        let request = string(&body, "request_id")?;
        if s.requests.contains(request) {
            return Ok(s.response(&body));
        }
        if s.runtime.automation.is_some()
            && [
                "submit",
                "convert",
                "start_cycle",
                "retry",
                "configure_automation",
            ]
            .contains(&action)
        {
            return Err("请先关闭自动化，再进行手动操作或修改配置".into());
        }
        match action {
            "settle_close" => {
                if time < 54_000_000 {
                    return Err("请先将回放推进至收盘，再执行盘后结算".into());
                }
                if s.runtime.orders.iter().any(|o| o.active())
                    || s.runtime.cycles.iter().any(|c| c.active())
                {
                    return Err("请先完成或停止未完成委托，再执行盘后结算".into());
                }
                let data = settlement::PostClose::load(base, &s.runtime);
                s.append(Action::PostClose(data));
                // Settlement updates existing conversion rows, so invalidate incremental history.
                s.revision += 1;
            }
            "configure_account" => {
                if !s.commands.is_empty() || s.opening.is_some() {
                    return Err("请先清空执行记录，再修改初始资金".into());
                }
                let capital = number(&body, "initial_capital")
                    .and_then(price)
                    .ok_or("初始资金应为有效正数")?;
                s.runtime.capital = account::Capital(capital as u128);
            }
            "submit" => {
                let code = string(&body, "code")?;
                if s.runtime.cycle_unfinished() {
                    return Err("当前整轮尚未完成，不能提交新的手动操作".into());
                }
                let asset = string(&body, "asset")?;
                if !["etf", "stock"].contains(&asset) {
                    return Err("未知委托资产类型".into());
                }
                let direction = string(&body, "direction")?;
                if !["申购", "赎回"].contains(&direction) {
                    return Err("未知套利方向".into());
                }
                let units = integer(&body, "units")?;
                let rule = &body["rule"];
                cycles::validate_rule(rule)?;
                if !s.plans.contains_key(code) {
                    let p = load_plan(base, date, code)?;
                    s.plans.insert(code.into(), p);
                }
                let plan = &s.plans[code];
                let targets = if asset == "etf" {
                    vec![(code.to_owned(), plan.unit)]
                } else {
                    plan.stocks.clone()
                };
                if targets.is_empty() {
                    return Err("该篮子没有可提交的实物成分".into());
                }
                let buy = if asset == "etf" {
                    direction == "赎回"
                } else {
                    direction == "申购"
                };
                s.next_batch += 1;
                let batch = s.next_batch;
                let mut specs = vec![];
                for (symbol, qty) in targets {
                    s.load_market(base, date, &symbol, asset);
                    let market = &s.markets[&symbol];
                    let frame = market.at(time).map(|i| &market.frames[i]);
                    let limit = quoted_price(frame, rule);
                    let error = market.error.clone();
                    s.next_id += 1;
                    specs.push(Spec {
                        id: s.next_id,
                        batch,
                        etf: code.into(),
                        code: symbol,
                        asset: asset.into(),
                        buy,
                        quantity: qty.checked_mul(units).ok_or("委托数量溢出")?,
                        limit,
                        error,
                        rule: rule.clone(),
                    });
                }
                s.append(Action::Submit(specs));
            }
            "configure_automation" => {
                let threshold = number(&body, "threshold")
                    .filter(|v| v.is_finite())
                    .ok_or("请填写溢价率阈值")?;
                let spec = s.prepare_cycle(base, date, time, &body)?;
                s.append(Action::Automation(Some(cycles::Automation::new(
                    spec, threshold,
                ))));
            }
            "disable_automation" => {
                s.append(Action::Automation(None));
            }
            "start_cycle" => {
                let spec = s.prepare_cycle(base, date, time, &body)?;
                s.append(Action::StartCycle(spec));
            }
            "stop_cycle" => {
                let id = integer(&body, "cycle_id")?;
                s.append(Action::StopCycle(id));
            }
            "retry" => {
                let id = integer(&body, "order_id")?;
                let old = s
                    .runtime
                    .orders
                    .iter()
                    .find(|o| o.spec.id == id)
                    .ok_or("委托不存在")?;
                if !matches!(old.status, "已拒绝" | "已撤单") {
                    return Err("仅可重试被拒绝或已撤销的剩余数量".into());
                }
                if s.runtime.cycle_unfinished() {
                    return Err("当前整轮尚未完成，不能提交新的手动操作".into());
                }
                let mut spec = old.spec.clone();
                spec.quantity -= old.filled;
                if spec.quantity == 0 {
                    return Err("没有未完成数量".into());
                }
                // Retrying a retry replaces it as well, so a previous rejection cannot be submitted twice.
                if s.runtime
                    .orders
                    .iter()
                    .any(|o| o.spec.rule["retry_of"] == id)
                {
                    return Err("该委托已重试，请查看新委托".into());
                }
                if s.markets
                    .get(&spec.code)
                    .is_some_and(|m| m.error.is_some() || m.frames.is_empty())
                {
                    s.markets.remove(&spec.code);
                }
                s.load_market(base, date, &spec.code, &spec.asset);
                let market = &s.markets[&spec.code];
                spec.limit = quoted_price(market.at(time).map(|i| &market.frames[i]), &spec.rule);
                spec.error = market.error.clone();
                spec.rule["retry_of"] = json!(id);
                s.next_id += 1;
                spec.id = s.next_id;
                s.append(Action::Submit(vec![spec]));
            }
            "convert" => {
                let code = string(&body, "code")?;
                if s.runtime.cycle_unfinished() {
                    return Err("当前整轮尚未完成，不能提交新的手动操作".into());
                }
                let direction = string(&body, "direction")?;
                if !["申购", "赎回"].contains(&direction) {
                    return Err("未知申赎方向".into());
                }
                let units = integer(&body, "units")?;
                if !s.plans.contains_key(code) {
                    let plan = load_plan(base, date, code)?;
                    s.plans.insert(code.into(), plan);
                }
                s.next_id += 1;
                let mut spec = Conversion::prepare(
                    s.next_id,
                    code,
                    direction == "申购",
                    units,
                    &s.plans[code],
                    base,
                    date,
                    time,
                    body["fees"].as_str(),
                );
                let stocks = s.plans[code].stocks.clone();
                s.load_market(base, date, code, "etf");
                for (stock, _) in stocks {
                    s.load_market(base, date, &stock, "stock");
                }
                if direction == "申购" {
                    let plan = &s.plans[code];
                    let mut replacements = vec![];
                    for (symbol, per_unit) in &plan.stocks {
                        let required = per_unit.checked_mul(units).ok_or("篮子数量溢出")?;
                        let missing = required.saturating_sub(s.runtime.available(symbol));
                        if let Some(row) = plan.basket.iter().find(|r| r["con_code"] == *symbol) {
                            if let Some(latest) = s.runtime.blocked_substitution_price(row, missing)
                            {
                                replacements.push((symbol.clone(), missing, latest));
                            }
                        }
                    }
                    spec.substitute_latest(plan, &replacements, body["fees"].as_str());
                    if let Some(error) = &spec.error {
                        return Err(error.clone());
                    }
                    let ids: Vec<_> = s
                        .runtime
                        .orders
                        .iter()
                        .filter(|o| {
                            o.active()
                                && o.spec.buy
                                && o.spec.etf == code
                                && replacements.iter().any(|(c, _, _)| *c == o.spec.code)
                        })
                        .map(|o| o.spec.id)
                        .collect();
                    for id in ids {
                        s.append(Action::Cancel(id));
                    }
                }
                s.append(Action::Convert(spec));
            }
            "cancel" => {
                let id = integer(&body, "order_id")?;
                let cycle = s
                    .runtime
                    .orders
                    .iter()
                    .find(|o| o.spec.id == id)
                    .and_then(|o| {
                        s.runtime
                            .cycles
                            .iter()
                            .find(|c| c.active() && c.spec.id == o.spec.batch)
                    })
                    .map(|c| c.spec.id);
                if let Some(cycle) = cycle {
                    s.append(Action::StopCycle(cycle));
                } else {
                    s.append(Action::Cancel(id));
                }
            }
            "reset" => {
                let capital = s.runtime.capital;
                let opening = s.opening.clone();
                let revision = s.revision + 1;
                let markets = std::mem::take(&mut s.markets);
                *s = Session::default();
                s.markets = markets;
                s.revision = revision;
                s.runtime = opening
                    .as_ref()
                    .map(|o| o.runtime())
                    .unwrap_or_else(|| Runtime {
                        capital,
                        ..Default::default()
                    });
                s.opening = opening;
                s.runtime.settle(base, date, 0);
                s.advance(time);
                s.runtime.settle(base, date, time);
            }
            _ => return Err("未知执行操作".into()),
        }
        s.requests.insert(request.into());
    }
    s.auto_close(base);
    if s.clock % 60_000 == 0 {
        let value = s.pnl_value();
        let clock = s.clock;
        s.pnl.insert(clock, value);
    }
    Ok(s.response(&body))
}

#[cfg(test)]
mod tests {
    use super::*;
    const T: u32 = 34_200_000;
    fn level(p: f64, q: u64) -> Level {
        Level {
            price: price(p).unwrap(),
            quantity: q,
        }
    }
    fn frame(time: u32, asks: &[(f64, u64)], bids: &[(f64, u64)]) -> Frame {
        let mut f = Frame {
            time,
            sequence: time as u64,
            last: Some(price(10.).unwrap()),
            asks: [Level::default(); 10],
            bids: [Level::default(); 10],
        };
        for (i, (p, q)) in asks.iter().enumerate() {
            f.asks[i] = level(*p, *q);
        }
        for (i, (p, q)) in bids.iter().enumerate() {
            f.bids[i] = level(*p, *q);
        }
        f
    }
    fn spec(id: u64, buy: bool, qty: u64, px: f64) -> Spec {
        Spec {
            id,
            batch: id,
            etf: "TEST.SH".into(),
            code: "TEST.SH".into(),
            asset: "etf".into(),
            buy,
            quantity: qty,
            limit: price(px),
            error: None,
            rule: json!({"mode":"fixed","price":px}),
        }
    }
    fn session(frames: Vec<Frame>) -> Session {
        Session {
            markets: HashMap::from([(
                "TEST.SH".into(),
                Arc::new(Market {
                    frames,
                    error: None,
                }),
            )]),
            ..Default::default()
        }
    }
    #[test]
    fn walks_depth_at_opposite_prices_with_limit_and_shared_snapshot_capacity() {
        let mut s = session(vec![
            frame(T, &[(10., 30), (10.1, 40), (10.2, 100)], &[(9.9, 500)]),
            frame(T + 2000, &[(10.05, 50)], &[]),
        ]);
        s.advance(T);
        s.append(Action::Submit(vec![spec(1, true, 100, 10.1)]));
        assert_eq!(s.runtime.orders[0].filled, 70);
        assert_eq!(s.runtime.orders[0].status, "部分成交");
        assert!((amount(s.runtime.spent) - 704.).abs() < 1e-9);
        s.append(Action::Submit(vec![spec(2, true, 100, 10.1)]));
        s.advance(T + 1000);
        s.advance(T + 1000);
        assert_eq!(s.runtime.orders[1].filled, 0);
        assert_eq!(s.runtime.fills.len(), 2);
        s.advance(T + 2000);
        assert_eq!(s.runtime.orders[0].filled, 100);
        assert_eq!(s.runtime.orders[1].filled, 20);
        assert_eq!(s.runtime.positions["TEST.SH"], 120);
        assert_eq!(s.runtime.fills[2].price, price(10.05).unwrap());
    }
    #[test]
    fn sells_reserve_holdings_cancel_releases_and_never_short() {
        let mut s = session(vec![frame(T, &[(10., 100)], &[(9.9, 40)])]);
        s.advance(T);
        s.append(Action::Submit(vec![spec(1, true, 100, 10.)]));
        s.append(Action::Submit(vec![spec(2, false, 80, 9.9)]));
        assert_eq!(s.runtime.orders[1].filled, 40);
        assert_eq!(s.runtime.positions["TEST.SH"], 60);
        assert_eq!(s.runtime.available("TEST.SH"), 20);
        assert_eq!(s.runtime.frozen("TEST.SH"), 40);
        s.append(Action::Submit(vec![spec(3, false, 30, 9.9)]));
        assert_eq!(s.runtime.orders[2].status, "已拒绝");
        s.append(Action::Cancel(2));
        assert_eq!(s.runtime.available("TEST.SH"), 60);
        assert_eq!(s.runtime.orders[1].filled, 40);
        assert_eq!(amount(s.runtime.received), 396.);
        assert_eq!(s.runtime.orders[1].status, "已撤单");
    }
    #[test]
    fn skips_no_intermediate_snapshot_and_rewind_reproduces_fills_and_branching() {
        let mut s = session(vec![
            frame(T, &[(11., 10)], &[]),
            frame(T + 1000, &[(10., 5)], &[]),
            frame(T + 2000, &[(11., 20)], &[]),
            frame(T + 4000, &[(10., 5)], &[]),
        ]);
        s.advance(T);
        s.append(Action::Submit(vec![spec(1, true, 10, 10.)]));
        s.advance(T + 3000);
        assert_eq!(s.runtime.orders[0].filled, 5);
        s.append(Action::Cancel(1));
        s.advance(T + 5000);
        let original = s.runtime.view(T + 5000);
        s.advance(T - 1);
        assert!(s.runtime.orders.is_empty());
        assert!(s.runtime.fills.is_empty());
        s.advance(T + 5000);
        assert_eq!(s.runtime.view(T + 5000), original);
        s.advance(T + 1500);
        s.append(Action::Submit(vec![spec(2, true, 10, 10.)]));
        s.advance(T + 5000);
        assert_eq!(s.runtime.orders[0].status, "已成交"); // Future cancellation was discarded.
        assert_eq!(s.runtime.orders[1].filled, 0); // Existing order consumed this snapshot first.
    }
    #[test]
    fn ignores_auction_snapshots_and_does_not_use_future_book() {
        let mut s = session(vec![
            frame(T - 1000, &[(10., 100)], &[]),
            frame(T + 1000, &[(10., 7)], &[]),
        ]);
        assert!(s.markets["TEST.SH"].at(T - 2000).is_none());
        s.advance(T);
        s.append(Action::Submit(vec![spec(1, true, 10, 10.)]));
        assert_eq!(s.runtime.orders[0].filled, 0);
        s.advance(T + 1000);
        assert_eq!(s.runtime.orders[0].filled, 7);
        assert_eq!(s.runtime.fills[0].time, T + 1000);
    }
    #[test]
    fn request_idempotency_unit_scaling_quote_lock_and_missing_prices() {
        let base = "test";
        let date = "2025-11-13";
        let id = "execution-unit-test";
        let mut s = session(vec![
            frame(T, &[(10., 7)], &[(9.9, 10)]),
            frame(T + 1000, &[(10.1, 100)], &[]),
        ]);
        s.plans.insert(
            "TEST.SH".into(),
            Plan {
                unit: 10,
                stocks: vec![],
                ..Default::default()
            },
        );
        SESSIONS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .insert(format!("{base}/{id}/{date}"), Arc::new(Mutex::new(s)));
        let mut request = json!({"session":id,"date":date,"time":T,"action":"submit","request_id":"one","code":"TEST.SH","asset":"etf","direction":"赎回","units":2,"rule":{"mode":"book","side":"ask","level":1}});
        let first = handle(base, request.clone()).unwrap();
        assert_eq!(first["orders"][0]["quantity"], 20);
        assert_eq!(first["orders"][0]["filled"], 7);
        assert_eq!(first, handle(base, request.clone()).unwrap());
        request["action"] = json!("advance");
        request["time"] = json!(T + 1000);
        let later = handle(base, request.clone()).unwrap();
        assert_eq!(later["orders"][0]["filled"], 7); // The selected ask price stays locked at 10.
        request["action"] = json!("submit");
        request["request_id"] = json!("two");
        request["rule"]["level"] = json!(10);
        let fallback = handle(base, request.clone()).unwrap();
        assert_eq!(fallback["orders"][0]["status"], "已成交");
        assert_eq!(fallback["orders"][0]["limit"], 10.1);
        request["rule"] = json!({"mode":"fixed","price":0});
        request["request_id"] = json!("invalid");
        assert!(handle(base, request).is_err());
    }
    #[test]
    fn retry_only_unfilled_quantity_and_prevent_duplicate_retry() {
        let mut s = session(vec![
            frame(T, &[(10., 5)], &[]),
            frame(T + 1000, &[(10., 20)], &[]),
        ]);
        s.advance(T);
        let mut order = spec(1, true, 10, 10.);
        order.rule = json!({"mode":"fixed","price":10});
        s.next_id = 1;
        s.append(Action::Submit(vec![order]));
        s.append(Action::Cancel(1));
        SESSIONS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .insert("retry-test/id/2025-11-13".into(), Arc::new(Mutex::new(s)));
        let mut req = json!({"session":"id","date":"2025-11-13","time":T,"action":"retry","request_id":"r1","order_id":1});
        let first = handle("retry-test", req.clone()).unwrap();
        assert_eq!(first["orders"][0]["quantity"], 5);
        assert_eq!(first["orders"][1]["retryable"], false);
        assert_eq!(first, handle("retry-test", req.clone()).unwrap());
        req["request_id"] = json!("r2");
        assert!(handle("retry-test", req.clone()).is_err());
        req["action"] = json!("advance");
        req["time"] = json!(T + 1000);
        let result = handle("retry-test", req).unwrap();
        assert_eq!(result["positions"][0]["quantity"], 10);
    }
}
