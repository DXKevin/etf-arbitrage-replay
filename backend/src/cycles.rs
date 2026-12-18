use super::*;

pub(super) fn validate_rule(rule: &Value) -> Result<(), String> {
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
            let levels = if rule["side"] == "bid" {
                &frame?.bids
            } else {
                &frame?.asks
            };
            // A requested deep level may be empty at a price limit. Use the deepest
            // available level within the requested range; never invent opposing liquidity.
            levels
                .get(..=index)?
                .iter()
                .rev()
                .find(|level| level.price > 0 && level.quantity > 0)
                .map(|level| level.price)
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
    replacements: Vec<(String, u64, f64)>,
    pub(super) cash_reserved: u128,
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
            replacements: vec![],
            cash_reserved: 0,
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
    pub(super) fn blocked_substitution_price(&self, row: &Value, quantity: u64) -> Option<f64> {
        if row["sub_flag"] != "允许" || quantity == 0 {
            return None;
        }
        if row["suspended"] == true {
            return number(row, "suspended_reference").filter(|p| p.is_finite() && *p > 0.);
        }
        let code = row["con_code"].as_str()?;
        let upper = number(row, "up_limit").and_then(price)?;
        let latest = *self.last_prices.get(code)?;
        if latest < upper {
            return None;
        }
        let (_, book) = self.books.get(code)?;
        let available: u128 = book
            .asks
            .iter()
            .filter(|l| l.price > 0)
            .map(|l| l.quantity as u128)
            .sum();
        (available < quantity as u128).then_some(latest as f64 / SCALE)
    }
    fn substitute_blocked(&mut self, index: usize, time: u32) {
        let spec = self.cycles[index].spec.clone();
        for original in &spec.first {
            let Some(order_index) = self
                .orders
                .iter()
                .position(|o| o.spec.id == original.id && o.active())
            else {
                continue;
            };
            let order = &self.orders[order_index];
            if order.spec.asset != "stock" || !order.spec.buy {
                continue;
            }
            let quantity = order.spec.quantity - order.filled;
            let Some(row) = spec
                .plan
                .basket
                .iter()
                .find(|r| r["con_code"] == order.spec.code)
            else {
                continue;
            };
            let Some(latest) = self.blocked_substitution_price(row, quantity) else {
                continue;
            };
            let item = match settlement::Settlement::latest_price(
                row,
                &spec.plan,
                spec.conversion_id,
                &spec.code,
                &spec.date,
                quantity,
                latest,
                spec.fees.as_deref(),
            ) {
                Ok(item) => item,
                Err(error) => {
                    self.stop_cycle(spec.id, time, "已中止", &error);
                    return;
                }
            };
            let required = (item.prepaid * SCALE).round() as u128 + item.frozen();
            let released = order.spec.limit.unwrap_or(0) as u128 * quantity as u128;
            if required > self.available_cash() + released {
                self.stop_cycle(
                    spec.id,
                    time,
                    "已中止",
                    "可用资金不足，无法预留现金替代金额及保证金",
                );
                return;
            }
            let code = order.spec.code.clone();
            self.cycles[index].cash_reserved += required;
            self.cycles[index]
                .replacements
                .push((code.clone(), quantity, latest));
            let order = &mut self.orders[order_index];
            order.status = "已现金替代";
            order.retry_at = None;
            order.reason = if row["suspended"] == true {
                format!("停牌，剩余 {quantity} 股按除权昨收 {latest} 现金替代")
            } else {
                format!("涨停卖盘不足，剩余 {quantity} 股按最新价 {latest} 现金替代")
            };
            self.logs.push(json!({"time":time,"message":format!("整轮 {}：{}；替代金额 {:.2} 元，保证金 {:.2} 元",spec.id,order.reason,item.prepaid,amount(item.frozen()))}));
        }
    }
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
        c.cash_reserved = 0;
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
            if self.cycles[index].phase == 1 && self.cycles[index].spec.create {
                self.substitute_blocked(index, time);
                if !self.cycles[index].active() {
                    continue;
                }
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
            if orders.len() != specs.len()
                || orders
                    .iter()
                    .any(|o| o.filled != o.spec.quantity && o.status != "已现金替代")
            {
                continue;
            }
            if cycle.phase == 1 {
                let spec = cycle.spec.clone();
                let mut conversion = Conversion::prepare(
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
                conversion.substitute_latest(
                    &spec.plan,
                    &self.cycles[index].replacements,
                    spec.fees.as_deref(),
                );
                self.cycles[index].cash_reserved = 0;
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
                let suspended_substitution = asset == "stock"
                    && buy
                    && plan.basket.iter().any(|r| {
                        r["con_code"] == symbol
                            && r["sub_flag"] == "允许"
                            && r["suspended"] == true
                            && number(r, "suspended_reference")
                                .is_some_and(|p| p.is_finite() && p > 0.)
                    });
                if let Some(error) = &market.error {
                    if !suspended_substitution {
                        return Err(format!("{symbol}：{error}"));
                    }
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
    #[test]
    fn empty_deep_quotes_fall_back_within_requested_side_and_depth() {
        let mut f = frame(T, Some(1.60), 1.61, 100, 1.60, 100);
        for i in 1..4 {
            f.asks[i] = Level {
                price: price(1.61 + i as f64 * 0.01).unwrap(),
                quantity: 100,
            };
        }
        assert_eq!(
            quoted_price(Some(&f), &json!({"mode":"book","side":"ask","level":10})),
            price(1.64)
        );
        assert_eq!(
            quoted_price(Some(&f), &json!({"mode":"book","side":"ask","level":2})),
            price(1.62)
        );
        assert_eq!(
            quoted_price(Some(&f), &json!({"mode":"book","side":"bid","level":10})),
            price(1.60)
        );
        f.asks = [Level::default(); 10];
        assert_eq!(
            quoted_price(Some(&f), &json!({"mode":"book","side":"ask","level":10})),
            None
        );
        assert_eq!(
            quoted_price(Some(&f), &json!({"mode":"fixed","price":1.58})),
            price(1.58)
        );
        assert_eq!(
            quoted_price(Some(&f), &json!({"mode":"latest"})),
            price(1.60)
        );
    }
    #[test]
    fn automatic_close_stops_incomplete_cycle_without_discarding_filled_positions() {
        let mut s = limit_session("禁止");
        start(&mut s, true);
        assert_eq!(s.runtime.available("STOCK.SH"), 1);
        s.advance(54_000_000);
        s.auto_close_with(|_| settlement::PostClose::default());
        assert_eq!(s.runtime.cycles[0].status, "已停止");
        assert!(s.runtime.orders.iter().all(|o| !o.active()));
        assert_eq!(s.runtime.available("STOCK.SH"), 1);
        assert_eq!(s.runtime.frozen_cash(), 0);
        let end = s.view();
        s.advance(T - 1);
        s.advance(54_000_000);
        assert_eq!(s.view(), end);
    }
    fn limit_session(flag: &str) -> Session {
        let mut s = session();
        let plan = s.plans.get_mut("ETF.SH").unwrap();
        plan.pcf["settlement_date"] = json!("2025-11-17");
        plan.basket[0]["sub_flag"] = json!(flag);
        plan.basket[0]["cpr"] = json!(10);
        plan.basket[0]["up_limit"] = json!(5);
        s.markets.insert(
            "STOCK.SH".into(),
            Arc::new(Market {
                frames: vec![frame(T, Some(5.), 5., 1, 5., 10)],
                error: None,
            }),
        );
        s
    }
    #[test]
    fn limit_up_partial_fill_remainder_substitutes_without_fake_fills_and_replays() {
        let mut s = limit_session("允许");
        start(&mut s, true);
        let order = s
            .runtime
            .orders
            .iter()
            .find(|o| o.spec.code == "STOCK.SH")
            .unwrap();
        assert_eq!(order.filled, 1);
        assert_eq!(order.spec.quantity, 2);
        assert_eq!(order.status, "已现金替代");
        assert_eq!(
            s.runtime
                .fills
                .iter()
                .filter(|f| f.code == "STOCK.SH")
                .map(|f| f.quantity)
                .sum::<u64>(),
            1
        );
        assert_eq!(s.runtime.conversions[0]["substitution_cash"], 5.);
        assert_eq!(
            s.runtime.account_view()["cash_substitutions"][0]["quantity"],
            1
        );
        assert_eq!(
            s.runtime.account_view()["cash_substitutions"][0]["base"],
            5.
        );
        assert_eq!(
            s.runtime.account_view()["cash_substitutions"][0]["margin"],
            0.5
        );
        assert_eq!(amount(s.runtime.frozen_cash()), 0.5);
        s.advance(T + 3000);
        assert_eq!(s.runtime.cycles[0].status, "已完成");
        assert_eq!(s.runtime.available("STOCK.SH"), 0);
        let expected = s.view();
        s.advance(T - 1);
        s.advance(T + 3000);
        assert_eq!(s.view(), expected);
    }
    #[test]
    fn suspended_stock_without_quotes_substitutes_at_adjusted_reference() {
        let mut s = limit_session("允许");
        let row = &mut s.plans.get_mut("ETF.SH").unwrap().basket[0];
        row["suspended"] = json!(true);
        row["suspended_reference"] = json!(4.);
        s.markets.insert(
            "STOCK.SH".into(),
            Arc::new(Market {
                frames: vec![],
                error: Some("行情缺失".into()),
            }),
        );
        start(&mut s, true);
        assert_eq!(s.runtime.orders[0].filled, 0);
        assert_eq!(s.runtime.orders[0].status, "已现金替代");
        assert!(s.runtime.orders[0].reason.contains("除权昨收"));
        assert_eq!(
            s.runtime.account_view()["cash_substitutions"][0]["base"],
            8.
        );
        assert_eq!(
            s.runtime.account_view()["cash_substitutions"][0]["margin"],
            0.8
        );
        assert_eq!(s.runtime.available("STOCK.SH"), 0);
        s.advance(T + 3000);
        assert_eq!(s.runtime.cycles[0].status, "已完成");
        let expected = s.view();
        s.advance(T - 1);
        s.advance(T + 3000);
        assert_eq!(s.view(), expected);
        let runtime = Runtime::default();
        assert_eq!(
            runtime.blocked_substitution_price(
                &json!({"sub_flag":"禁止","suspended":true,"suspended_reference":4}),
                2
            ),
            None
        );
        assert_eq!(
            runtime.blocked_substitution_price(&json!({"sub_flag":"允许","suspended":true}), 2),
            None
        );
        assert_eq!(
            runtime
                .blocked_substitution_price(&json!({"sub_flag":"允许","suspended_reference":4}), 2),
            None
        );
    }
    #[test]
    fn prohibited_and_non_limit_up_stocks_stay_physical() {
        for (flag, upper) in [("禁止", 5.), ("允许", 6.)] {
            let mut s = limit_session(flag);
            s.plans.get_mut("ETF.SH").unwrap().basket[0]["up_limit"] = json!(upper);
            start(&mut s, true);
            assert!(s.runtime.settlements.is_empty());
            assert!(s.runtime.conversions.is_empty());
            assert_eq!(s.runtime.orders[0].status, "部分成交");
        }
    }
    #[test]
    fn manual_conversion_cancels_unfilled_buy_and_substitutes_only_missing_shares() {
        let base = "optional-manual";
        let key = format!("{base}/s/2025-11-13");
        SESSIONS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .insert(key, Arc::new(Mutex::new(limit_session("允许"))));
        let body = json!({"session":"s","date":"2025-11-13","time":T,"action":"submit","request_id":"buy","code":"ETF.SH","units":1,"direction":"申购","asset":"stock","rule":{"mode":"latest"}});
        let bought = handle(base, body.clone()).unwrap();
        assert_eq!(bought["orders"][0]["filled"], 1);
        let mut body = body;
        body["action"] = json!("convert");
        body["request_id"] = json!("convert");
        let converted = handle(base, body.clone()).unwrap();
        assert_eq!(converted["conversions"][0]["status"], "已完成");
        assert_eq!(converted["account"]["cash_substitutions"][0]["quantity"], 1);
        assert_eq!(converted["orders"][0]["status"], "已撤单");
        assert_eq!(converted["orders"][0]["filled"], 1);
        assert_eq!(converted["account"]["frozen_cash"], 0.5);
        assert_eq!(converted, handle(base, body.clone()).unwrap());
        body["action"] = json!("advance");
        body["time"] = json!(T - 1);
        handle(base, body.clone()).unwrap();
        body["time"] = json!(T);
        assert_eq!(converted, handle(base, body).unwrap());
    }
    #[test]
    fn optional_cash_reservation_releases_on_stop_before_conversion() {
        let mut s = limit_session("允许");
        s.advance(T);
        let body = json!({"code":"ETF.SH","direction":"申购","units":1,"quotes":{"etf":{"mode":"latest"},"stock":{"mode":"latest"}}});
        let mut spec = s.prepare_cycle("test", "2025-11-13", T, &body).unwrap();
        let mut extra = spec.first[0].clone();
        extra.id = 999;
        extra.code = "WAIT.SH".into();
        extra.limit = None;
        spec.first.push(extra);
        s.append(Action::StartCycle(spec));
        assert!(s.runtime.conversions.is_empty());
        assert_eq!(amount(s.runtime.cycles[0].cash_reserved), 5.5);
        assert_eq!(amount(s.runtime.frozen_cash()), 5.5);
        let id = s.runtime.cycles[0].spec.id;
        s.append(Action::StopCycle(id));
        assert_eq!(s.runtime.frozen_cash(), 0);
        assert!(s.runtime.settlements.is_empty());
        assert_eq!(amount(s.runtime.spent), 5.);
        assert_eq!(s.runtime.available("STOCK.SH"), 1);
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
