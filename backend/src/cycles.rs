use super::*;

fn validate_rule(rule: &Value) -> Result<(), String> {
    match rule["mode"].as_str() {
        Some("fixed") if number(rule, "price").and_then(price).is_some() => Ok(()),
        Some("latest") => Ok(()),
        Some("book")
            if [Some("bid"), Some("ask")].contains(&rule["side"].as_str())
                && integer(rule, "level").is_ok_and(|n| n <= 10) =>
        {
            Ok(())
        }
        _ => Err("请设置有效报价：固定价格、最新价或买卖 1–10 档".into()),
    }
}
pub(super) fn quoted_price(frame: Option<&Frame>, rule: &Value) -> Option<u64> {
    match rule["mode"].as_str() {
        Some("fixed") => number(rule, "price").and_then(price),
        Some("latest") => frame?.last,
        Some("book") => {
            let index = integer(rule, "level").ok()?.checked_sub(1)? as usize;
            let level = if rule["side"] == "bid" {
                frame?.bids.get(index)?
            } else {
                frame?.asks.get(index)?
            };
            (level.price > 0).then_some(level.price)
        }
        _ => None,
    }
}
#[derive(Clone)]
pub(super) struct CycleSpec {
    pub(super) id: u64,
    code: String,
    create: bool,
    units: u64,
    pub(super) first: Vec<Spec>,
    last: Vec<Spec>,
    conversion_id: u64,
    plan: Plan,
    base: String,
    date: String,
    fees: Option<String>,
}
pub(super) struct Cycle {
    pub(super) spec: CycleSpec,
    phase: u8,
    status: &'static str,
    message: String,
    started: u32,
    updated: u32,
}
impl Cycle {
    pub(super) fn new(spec: CycleSpec, time: u32) -> Self {
        Self {
            spec,
            phase: 1,
            status: "执行中",
            message: "等待买入全部成交".into(),
            started: time,
            updated: time,
        }
    }
    pub(super) fn active(&self) -> bool {
        self.status == "执行中"
    }
    pub(super) fn view(&self) -> Value {
        json!({"id":self.spec.id,"code":self.spec.code,"direction":if self.spec.create {"申购"}else{"赎回"},"units":self.spec.units,"phase":self.phase,"status":self.status,"message":self.message,"started":self.started,"updated":self.updated})
    }
}
impl Runtime {
    pub(super) fn cycle_unfinished(&self) -> bool {
        self.cycles.iter().any(|c| c.status != "已完成")
    }
    pub(super) fn stop_cycle(&mut self, id: u64, time: u32, status: &'static str, message: &str) {
        let Some(c) = self
            .cycles
            .iter_mut()
            .find(|c| c.spec.id == id && c.active())
        else {
            return;
        };
        c.status = status;
        c.message = message.into();
        c.updated = time;
        let ids: Vec<_> = self
            .orders
            .iter()
            .filter(|o| o.spec.batch == id && o.active())
            .map(|o| o.spec.id)
            .collect();
        for id in ids {
            self.apply(&Command {
                time,
                action: Action::Cancel(id),
            });
        }
        self.logs
            .push(json!({"time":time,"message":format!("整轮 {id} {status}：{message}")}));
    }
    pub(super) fn tick_cycles(&mut self, time: u32) {
        if !continuous(time) {
            return;
        }
        for index in 0..self.cycles.len() {
            if !self.cycles[index].active() {
                continue;
            }
            let cycle = &self.cycles[index];
            let specs = if cycle.phase == 1 {
                &cycle.spec.first
            } else {
                &cycle.spec.last
            };
            let orders: Vec<_> = specs
                .iter()
                .filter_map(|s| self.orders.iter().find(|o| o.spec.id == s.id))
                .collect();
            if let Some(order) = orders
                .iter()
                .find(|o| matches!(o.status, "已拒绝" | "已撤单"))
            {
                let message = format!("{} {} {}", order.spec.code, order.status, order.reason);
                self.stop_cycle(cycle.spec.id, time, "已中止", &message);
                continue;
            }
            if orders.len() != specs.len() || orders.iter().any(|o| o.filled != o.spec.quantity) {
                continue;
            }
            if cycle.phase == 1 {
                let spec = cycle.spec.clone();
                let conversion = Conversion::prepare(
                    spec.conversion_id,
                    &spec.code,
                    spec.create,
                    spec.units,
                    &spec.plan,
                    &spec.base,
                    &spec.date,
                    time,
                    spec.fees.as_deref(),
                );
                self.convert(&conversion, time);
                let result = self.conversions.last().unwrap();
                if result["status"] != "已完成" {
                    let reason = result["reason"].as_str().unwrap_or("申赎失败").to_string();
                    self.cycles[index].phase = 2;
                    self.stop_cycle(spec.id, time, "已中止", &reason);
                    continue;
                }
                let mut sells = spec.last;
                for order in &mut sells {
                    order.limit =
                        quoted_price(self.books.get(&order.code).map(|(_, f)| f), &order.rule);
                }
                self.cycles[index].phase = 3;
                self.cycles[index].message = "等待卖出全部成交".into();
                self.cycles[index].updated = time;
                self.apply(&Command {
                    time,
                    action: Action::Submit(sells),
                });
                // The newly submitted sells may all complete against this same snapshot.
                if self.cycles[index].spec.last.iter().any(|s| {
                    self.orders
                        .iter()
                        .any(|o| o.spec.id == s.id && o.filled < o.spec.quantity)
                }) {
                    continue;
                }
            }
            self.cycles[index].status = "已完成";
            self.cycles[index].message = "买入、申赎、卖出均已完成".into();
            self.cycles[index].updated = time;
            self.logs.push(
                json!({"time":time,"message":format!("整轮 {} 已完成",self.cycles[index].spec.id)}),
            );
        }
    }
}
impl Session {
    pub(super) fn prepare_cycle(
        &mut self,
        base: &str,
        date: &str,
        time: u32,
        body: &Value,
    ) -> Result<CycleSpec, String> {
        let code = string(body, "code")?;
        let direction = string(body, "direction")?;
        if !["申购", "赎回"].contains(&direction) {
            return Err("未知套利方向".into());
        }
        if self.runtime.cycle_unfinished() {
            return Err("当前整轮尚未完成，不能开始下一轮".into());
        }
        if self
            .runtime
            .orders
            .iter()
            .any(|o| o.spec.etf == code && o.active())
        {
            return Err("该 ETF 尚有未完成委托，请先完成或撤销".into());
        }
        let units = integer(body, "units")?;
        let create = direction == "申购";
        for asset in ["etf", "stock"] {
            validate_rule(&body["quotes"][asset])?;
        }
        if !self.plans.contains_key(code) {
            self.plans.insert(code.into(), load_plan(base, date, code)?);
        }
        let plan = self.plans[code].clone();
        let fees = body["fees"].as_str().map(str::to_owned);
        // Validate conversion inputs before buying; fees are recalculated at the actual conversion time.
        let check = Conversion::prepare(
            0,
            code,
            create,
            units,
            &plan,
            base,
            date,
            time,
            fees.as_deref(),
        );
        if let Some(error) = check.error {
            return Err(error);
        }
        self.next_batch += 1;
        let id = self.next_batch;
        let mut first = vec![];
        let mut last = vec![];
        for asset in ["etf", "stock"] {
            let targets = if asset == "etf" {
                vec![(code.to_owned(), plan.unit)]
            } else {
                plan.stocks.clone()
            };
            let buy = if asset == "etf" { !create } else { create };
            for (symbol, qty) in targets {
                self.load_market(base, date, &symbol, asset);
                let market = &self.markets[&symbol];
                if let Some(error) = &market.error {
                    return Err(format!("{symbol}：{error}"));
                }
                let rule = body["quotes"][asset].clone();
                let limit = if buy {
                    quoted_price(market.at(time).map(|i| &market.frames[i]), &rule)
                } else {
                    None
                };
                self.next_id += 1;
                let spec = Spec {
                    id: self.next_id,
                    batch: id,
                    etf: code.into(),
                    code: symbol,
                    asset: asset.into(),
                    buy,
                    quantity: qty.checked_mul(units).ok_or("数量溢出")?,
                    limit,
                    error: None,
                    rule,
                };
                if buy {
                    first.push(spec)
                } else {
                    last.push(spec)
                }
            }
        }
        self.next_id += 1;
        Ok(CycleSpec {
            id,
            code: code.into(),
            create,
            units,
            first,
            last,
            conversion_id: self.next_id,
            plan,
            base: base.into(),
            date: date.into(),
            fees,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const T: u32 = 34_200_000;
    fn frame(t: u32, last: Option<f64>, ask: f64, aq: u64, bid: f64, bq: u64) -> Frame {
        let mut f = Frame {
            time: t,
            sequence: t as u64,
            last: last.and_then(price),
            bids: [Level::default(); 10],
            asks: [Level::default(); 10],
        };
        f.asks[0] = Level {
            price: price(ask).unwrap(),
            quantity: aq,
        };
        f.bids[0] = Level {
            price: price(bid).unwrap(),
            quantity: bq,
        };
        f
    }
    fn session() -> Session {
        let mut s = Session::default();
        s.markets.insert(
            "ETF.SH".into(),
            Arc::new(Market {
                frames: vec![
                    frame(T, Some(2.), 2., 10, 2., 4),
                    frame(T + 3000, Some(2.), 2., 10, 2., 6),
                ],
                error: None,
            }),
        );
        s.markets.insert(
            "STOCK.SH".into(),
            Arc::new(Market {
                frames: vec![
                    frame(T, None, 5., 1, 5., 10),
                    frame(T + 1000, Some(5.), 5., 1, 5., 10),
                    frame(T + 2000, Some(6.), 5., 1, 5., 10),
                ],
                error: None,
            }),
        );
        s.plans.insert(
            "ETF.SH".into(),
            Plan {
                unit: 10,
                stocks: vec![("STOCK.SH".into(), 2)],
                pcf: json!({"creation_redemption":"申购和赎回皆允许","estimated_cash_component":1}),
                basket: vec![json!({"con_code":"STOCK.SH","qty":2,"sub_flag":"允许"})],
            },
        );
        s
    }
    #[test]
    fn automation_threshold_lock_disable_and_stable_ids() {
        let mut s = session();
        s.advance(T);
        let body = json!({"code":"ETF.SH","direction":"申购","units":1,"quotes":{"etf":{"mode":"latest"},"stock":{"mode":"latest"}}});
        let spec = s.prepare_cycle("test", "2025-11-13", T, &body).unwrap();
        let auto = Automation::new(spec, 0.2);
        assert!(auto.triggered(0.2));
        assert!(!auto.triggered(0.19));
        let mut discount = auto.clone();
        discount.template.create = false;
        discount.threshold = -0.2;
        assert!(discount.triggered(-0.3));
        assert!(!discount.triggered(-0.1));
        s.runtime.automation = Some(auto.clone());
        s.runtime.tick_automation_with(T, |_| Ok(None));
        s.runtime.tick_automation_with(T, |_| Ok(Some(0.1)));
        assert!(s.runtime.orders.is_empty());
        s.runtime.tick_automation_with(T, |_| Ok(Some(0.2)));
        assert_eq!(s.runtime.cycles.len(), 1);
        let id = s.runtime.cycles[0].spec.id;
        s.runtime
            .tick_automation_with(T + 1000, |_| panic!("must not evaluate another cycle"));
        assert_eq!(s.runtime.cycles.len(), 1);
        s.append(Action::Automation(None));
        s.advance(T + 3000);
        assert_eq!(s.runtime.cycles[0].status, "已完成");
        assert!(s.runtime.automation.is_none());
        let mut replay = session();
        replay.advance(T);
        replay.runtime.automation = Some(auto);
        replay.runtime.tick_automation_with(T, |_| Ok(Some(0.2)));
        assert_eq!(replay.runtime.cycles[0].spec.id, id);
        replay
            .runtime
            .tick_automation_with(42_000_000, |_| panic!("lunch must not evaluate"));
    }
    fn start(s: &mut Session, create: bool) {
        s.advance(T);
        let request = json!({"code":"ETF.SH","direction":if create {"申购"}else{"赎回"},"units":1,"quotes":{"etf":{"mode":"latest"},"stock":{"mode":"latest"}}});
        let spec = s.prepare_cycle("test", "2025-11-13", T, &request).unwrap();
        s.append(Action::StartCycle(spec));
    }
    #[test]
    fn waits_for_quote_then_partial_fills_then_converts_and_sells_without_future_prices() {
        let mut s = session();
        start(&mut s, true);
        assert_eq!(s.runtime.orders[0].status, "等待报价");
        assert!(s.runtime.conversions.is_empty());
        s.advance(T + 1000);
        assert_eq!(s.runtime.orders[0].filled, 1);
        assert!(s.runtime.conversions.is_empty());
        s.advance(T + 2000);
        assert_eq!(s.runtime.orders[0].filled, 2);
        assert_eq!(s.runtime.orders[0].spec.limit, price(5.));
        assert_eq!(s.runtime.conversions.len(), 1);
        assert_eq!(s.runtime.orders[1].filled, 4);
        assert_eq!(s.runtime.cycles[0].phase, 3);
        s.advance(T + 3000);
        assert_eq!(s.runtime.cycles[0].status, "已完成");
        assert_eq!(s.runtime.available("ETF.SH"), 0);
        assert_eq!(s.runtime.available("STOCK.SH"), 0);
        assert_eq!(amount(s.runtime.received) - amount(s.runtime.spent), 9.);
        let expected = s.runtime.view(T + 3000);
        let mut jump = session();
        start(&mut jump, true);
        jump.advance(T + 3000);
        assert_eq!(jump.runtime.view(T + 3000), expected);
        s.advance(T - 1);
        assert!(s.runtime.cycles.is_empty());
        s.advance(T + 3000);
        assert_eq!(s.runtime.view(T + 3000), expected);
    }
    #[test]
    fn cycle_remains_locked_during_sell_requote_then_completes_once() {
        let mut s = session();
        s.markets.insert(
            "ETF.SH".into(),
            Arc::new(Market {
                frames: vec![
                    frame(T, Some(2.), 2., 10, 1., 10),
                    frame(T + 3000, Some(1.), 1., 10, 1., 10),
                ],
                error: None,
            }),
        );
        start(&mut s, true);
        s.advance(T + 4999);
        assert!(s.runtime.cycle_unfinished());
        assert_eq!(s.runtime.frozen("ETF.SH"), 10);
        assert_eq!(s.runtime.orders[1].filled, 0);
        s.advance(T + 5000);
        assert!(!s.runtime.cycle_unfinished());
        assert_eq!(s.runtime.cycles[0].status, "已完成");
        assert_eq!(s.runtime.orders.len(), 2);
        assert_eq!(s.runtime.orders[1].requeues, 1);
        assert_eq!(s.runtime.orders[1].filled, 10);
        assert_eq!(s.runtime.conversions.len(), 1);
        assert_eq!(s.runtime.frozen("ETF.SH"), 0);
        let expected = s.view();
        s.advance(T - 1);
        s.advance(T + 5000);
        assert_eq!(s.view(), expected);
    }
    #[test]
    fn redemption_waits_for_stock_quote_and_never_sells_before_conversion() {
        let mut s = session();
        start(&mut s, false);
        assert_eq!(s.runtime.orders[0].filled, 10);
        assert_eq!(s.runtime.conversions.len(), 1);
        assert_eq!(s.runtime.orders[1].status, "等待报价");
        assert_eq!(s.runtime.available("STOCK.SH"), 0);
        assert_eq!(s.runtime.frozen("STOCK.SH"), 2);
        s.advance(T + 1000);
        assert_eq!(s.runtime.cycles[0].status, "已完成");
        assert_eq!(s.runtime.available("STOCK.SH"), 0);
        assert_eq!(amount(s.runtime.received) - amount(s.runtime.spent), -9.);
    }
    #[test]
    fn stop_cancels_remainders_preserves_fills_and_rewind_replays_stop() {
        let mut s = session();
        start(&mut s, true);
        s.advance(T + 1000);
        let id = s.runtime.cycles[0].spec.id;
        s.append(Action::StopCycle(id));
        s.advance(T + 3000);
        assert_eq!(s.runtime.cycles[0].status, "已停止");
        assert_eq!(s.runtime.positions["STOCK.SH"], 1);
        assert_eq!(s.runtime.orders[0].status, "已撤单");
        assert!(s.runtime.conversions.is_empty());
        let expected = s.runtime.view(T + 3000);
        s.advance(T - 1);
        s.advance(T + 3000);
        assert_eq!(s.runtime.view(T + 3000), expected);
        s.advance(T + 500);
        s.append(Action::StopCycle(id));
        s.advance(T + 3000);
        assert!(s.runtime.positions.is_empty());
    }
    #[test]
    fn locks_all_symbols_until_final_sell_completes_and_relocks_on_rewind() {
        let mut s = session();
        start(&mut s, true);
        let other = json!({"code":"OTHER.SH","direction":"赎回"});
        for time in [T, T + 1000, T + 2000] {
            s.advance(time);
            assert!(s.runtime.cycle_unfinished());
            assert!(
                s.prepare_cycle("test", "2025-11-13", time, &other)
                    .err()
                    .unwrap()
                    .contains("尚未完成")
            );
        }
        s.advance(T + 3000);
        assert!(!s.runtime.cycle_unfinished());
        let next = json!({"code":"ETF.SH","direction":"申购","units":1,"quotes":{"etf":{"mode":"latest"},"stock":{"mode":"latest"}}});
        assert!(
            s.prepare_cycle("test", "2025-11-13", T + 3000, &next)
                .is_ok()
        );
        s.advance(T + 2000);
        assert!(s.runtime.cycle_unfinished());
        let id = s.runtime.cycles[0].spec.id;
        s.append(Action::StopCycle(id));
        assert!(s.runtime.cycle_unfinished());
        assert!(
            s.prepare_cycle("test", "2025-11-13", T + 2000, &next)
                .is_err()
        );
    }
    #[test]
    fn api_cannot_bypass_cycle_lock_with_other_symbol_or_manual_steps() {
        let mut s = session();
        start(&mut s, true);
        let key = "cycle-lock/cycle-lock/2025-11-13".to_string();
        SESSIONS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .insert(key, Arc::new(Mutex::new(s)));
        for action in ["start_cycle", "submit", "convert"] {
            let body = json!({"session":"cycle-lock","date":"2025-11-13","time":T,"request_id":action,"action":action,"code":"OTHER.SH","direction":"申购"});
            assert!(
                handle("cycle-lock", body)
                    .err()
                    .unwrap()
                    .contains("尚未完成")
            );
        }
    }
    #[test]
    fn no_second_start_and_invalid_conversion_does_not_buy() {
        let mut s = session();
        start(&mut s, true);
        let body = json!({"code":"ETF.SH","direction":"申购","units":1,"quotes":{"etf":{"mode":"latest"},"stock":{"mode":"latest"}}});
        assert!(s.prepare_cycle("test", "2025-11-13", T, &body).is_err());
        let mut bad = session();
        bad.plans.get_mut("ETF.SH").unwrap().pcf["creation_redemption"] = json!("仅允许赎回");
        bad.advance(T);
        assert!(bad.prepare_cycle("test", "2025-11-13", T, &body).is_err());
        assert!(bad.runtime.orders.is_empty());
    }
}

#[derive(Clone)]
pub(super) struct Automation {
    pub(super) enabled_at: u32,
    template: CycleSpec,
    threshold: f64,
    rounds: u64,
    signal: Option<f64>,
    error: Option<String>,
}
impl Automation {
    pub(super) fn new(template: CycleSpec, threshold: f64) -> Self {
        Self {
            enabled_at: 0,
            template,
            threshold,
            rounds: 0,
            signal: None,
            error: None,
        }
    }
    pub(super) fn view(&self) -> Value {
        json!({"code":self.template.code,"direction":if self.template.create {"申购"}else{"赎回"},"units":self.template.units,"threshold":self.threshold,"rounds":self.rounds,"signal":self.signal,"error":self.error})
    }
    fn triggered(&self, signal: f64) -> bool {
        if self.template.create {
            signal >= self.threshold
        } else {
            signal <= self.threshold
        }
    }
}
impl Runtime {
    pub(super) fn tick_automation(&mut self, time: u32) {
        self.tick_automation_with(time, |auto| {
            crate::replay_buffer::with_day(&auto.template.base, &auto.template.date, time, |day| {
                Ok(day.signal(&auto.template.code, time))
            })
        });
    }
    fn tick_automation_with(
        &mut self,
        time: u32,
        signal: impl FnOnce(&Automation) -> Result<Option<f64>, String>,
    ) {
        if !continuous(time) || self.cycle_unfinished() || self.orders.iter().any(|o| o.active()) {
            return;
        }
        let Some(mut auto) = self.automation.take() else {
            return;
        };
        if auto.error.is_some() || time <= auto.enabled_at {
            self.automation = Some(auto);
            return;
        }
        match signal(&auto) {
            Ok(signal) => auto.signal = signal,
            Err(error) => {
                auto.error = Some(error);
                self.automation = Some(auto);
                return;
            }
        }
        if auto.signal.is_some_and(|s| auto.triggered(s)) {
            let mut spec = auto.template.clone();
            // Disjoint from manual IDs, stable across rewind and independent of polling speed.
            let base = 1_000_000_000_000 + time as u64 * 10_000;
            spec.id = base;
            for (i, order) in spec
                .first
                .iter_mut()
                .chain(spec.last.iter_mut())
                .enumerate()
            {
                order.id = base + i as u64 + 1;
                order.batch = base;
                order.limit =
                    quoted_price(self.books.get(&order.code).map(|(_, f)| f), &order.rule);
            }
            spec.conversion_id = base + spec.first.len() as u64 + spec.last.len() as u64 + 1;
            auto.rounds += 1;
            self.apply(&Command {
                time,
                action: Action::StartCycle(spec),
            });
            self.tick_cycles(time);
        }
        self.automation = Some(auto);
    }
}
