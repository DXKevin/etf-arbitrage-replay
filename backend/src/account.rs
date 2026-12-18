use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) struct Capital(pub(super) u128);
impl Default for Capital {
    fn default() -> Self {
        Self(10_000_000_000_000)
    }
}
impl Runtime {
    pub(super) fn equity(&self) -> Option<f64> {
        let mut total = amount(self.capital.0 + self.received - self.spent);
        for (code, qty) in self.positions.iter().filter(|(_, q)| **q > 0) {
            total += amount(*self.last_prices.get(code)? as u128 * *qty as u128);
        }
        Some(
            total
                + self.settlements.iter().map(|s| s.pending()).sum::<f64>()
                + self.pending_components(),
        )
    }

    pub(super) fn frozen_cash(&self) -> u128 {
        self.orders
            .iter()
            .filter(|o| o.spec.buy && o.active())
            .map(|o| o.spec.limit.unwrap_or(0) as u128 * (o.spec.quantity - o.filled) as u128)
            .sum::<u128>()
            + self.settlements.iter().map(|s| s.frozen()).sum::<u128>()
            + self.cycles.iter().map(|c| c.cash_reserved).sum::<u128>()
    }
    pub(super) fn available_cash(&self) -> u128 {
        (self.capital.0 + self.received).saturating_sub(self.spent + self.frozen_cash())
    }
    pub(super) fn account_view(&self) -> Value {
        let cash = self.capital.0 + self.received - self.spent;
        let mut market_value = 0_u128;
        let mut missing = 0;
        for (code, qty) in self.positions.iter().filter(|(_, q)| **q > 0) {
            if let Some(px) = self.last_prices.get(code) {
                market_value += *px as u128 * *qty as u128;
            } else {
                missing += 1;
            }
        }
        let pending_cash: f64 = self.settlements.iter().map(|s| s.pending()).sum();
        let equity = (missing == 0)
            .then(|| amount(cash + market_value) + pending_cash + self.pending_components());
        let pending: Vec<_> = self.conversions.iter().rev().filter(|c| c["status"] == "已完成")
            .map(|c| json!({"id":c["id"],"date":c["date"],"time":c["time"],"code":c["code"],"direction":c["direction"],"units":c["units"],
                "estimated_cash_component":c["cash_component"],"final_cash_component":c["final_cash_component"],"cash_adjustment":c["cash_adjustment"],"status":c["component_status"].as_str().unwrap_or("待最终现金差额"),"reason":c["component_reason"]})).collect();
        json!({"initial_capital":amount(self.capital.0),"cash_balance":amount(cash),"frozen_cash":amount(self.frozen_cash()),
            "available_cash":amount(self.available_cash()),"market_value":(missing==0).then(||amount(market_value)),
            "equity":equity,"pnl":equity.map(|v|v-amount(self.capital.0)),"missing_prices":missing,"pending_settlements":pending,"cash_substitutions":self.settlements,"pending_substitution_value":pending_cash})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const T: u32 = 34_200_000;
    fn spec(id: u64, quantity: u64, limit: Option<u64>) -> Spec {
        Spec {
            id,
            batch: id,
            etf: "TEST.SH".into(),
            code: "TEST.SH".into(),
            asset: "etf".into(),
            buy: true,
            quantity,
            limit,
            error: None,
            rule: json!({"mode":"latest"}),
        }
    }
    fn frame(time: u32, last: Option<f64>, quantity: u64) -> Frame {
        let mut asks = [Level::default(); 10];
        asks[0] = Level {
            price: price(9.).unwrap(),
            quantity,
        };
        Frame {
            time,
            sequence: time as u64,
            last: last.and_then(price),
            asks,
            bids: [Level::default(); 10],
        }
    }
    fn session() -> Session {
        let mut s = Session::default();
        s.runtime.capital = Capital(1_000_000_000); // 1,000 yuan
        s.markets.insert(
            "TEST.SH".into(),
            Arc::new(Market {
                frames: vec![
                    frame(T, Some(9.), 40),
                    frame(T + 1000, None, 10),
                    frame(T + 2000, Some(11.), 50),
                ],
                error: None,
            }),
        );
        s.advance(T);
        s
    }
    #[test]
    fn cash_reserves_price_improvement_cancel_and_mark_to_market_rewind() {
        let mut s = session();
        s.append(Action::Submit(vec![spec(1, 100, price(10.))]));
        let a = s.runtime.account_view();
        assert_eq!(a["cash_balance"], 640.);
        assert_eq!(a["frozen_cash"], 600.);
        assert_eq!(a["available_cash"], 40.);
        assert_eq!(a["market_value"], 360.);
        assert_eq!(a["pnl"], 0.);
        s.append(Action::Submit(vec![spec(2, 5, price(10.))]));
        assert_eq!(s.runtime.orders[1].reason, "可用资金不足");
        s.advance(T + 1000);
        assert_eq!(s.runtime.account_view()["market_value"], 450.); // zero/missing last does not erase earlier trade
        s.append(Action::Cancel(1));
        assert_eq!(s.runtime.available_cash(), 550_000_000);
        s.advance(T + 2000);
        let end = s.view();
        assert_eq!(end["account"]["pnl"], 100.);
        s.advance(T - 1);
        assert_eq!(s.runtime.account_view()["equity"], 1000.);
        assert_eq!(s.view()["account"]["configurable"], false);
        s.advance(T + 2000);
        assert_eq!(s.view(), end);
    }
    #[test]
    fn waiting_quote_reserves_only_when_known_and_cannot_overspend() {
        let mut s = session();
        s.runtime.books.get_mut("TEST.SH").unwrap().1.last = None;
        s.append(Action::Submit(vec![spec(1, 200, None)]));
        assert_eq!(s.runtime.orders[0].status, "等待报价");
        assert_eq!(s.runtime.frozen_cash(), 0);
        s.advance(T + 2000);
        assert_eq!(s.runtime.orders[0].status, "已拒绝");
        assert_eq!(s.runtime.orders[0].filled, 0);
        assert_eq!(s.runtime.available_cash(), 1_000_000_000);
    }
    #[test]
    fn unknown_position_price_does_not_become_zero_equity() {
        let mut s = session();
        s.runtime.positions.insert("UNKNOWN.SH".into(), 1);
        let a = s.runtime.account_view();
        assert_eq!(a["missing_prices"], 1);
        assert!(a["equity"].is_null());
        assert!(a["pnl"].is_null());
        assert_eq!(a["cash_balance"], 1000.);
    }
    #[test]
    fn configuration_is_locked_across_rewind_and_reset_keeps_capital() {
        let base = "account-config-test";
        let request = |action: &str, id: &str, t| json!({"session":"account-config-test","date":"2025-11-13","action":action,"request_id":id,"time":t,"initial_capital":1234.56});
        let a = handle(base, request("configure_account", "1", T)).unwrap();
        assert_eq!(a["account"]["initial_capital"], 1234.56);
        handle(base,json!({"session":"account-config-test","date":"2025-11-13","action":"cancel","request_id":"2","time":T,"order_id":1})).unwrap();
        assert!(handle(base, request("configure_account", "3", T - 1)).is_err());
        let a = handle(base, request("reset", "4", T - 1)).unwrap();
        assert_eq!(a["account"]["initial_capital"], 1234.56);
        assert_eq!(a["account"]["configurable"], true);
    }
}

#[cfg(test)]
mod curve_tests {
    use super::*;
    const T: u32 = 34_200_000;
    fn session() -> Session {
        let mut s = Session::default();
        let frame = |time, last| Frame {
            time,
            sequence: time as u64,
            last: price(last),
            bids: [Level::default(); 10],
            asks: [Level {
                price: price(10.).unwrap(),
                quantity: 100,
            }; 10],
        };
        s.markets.insert(
            "TEST.SH".into(),
            Arc::new(Market {
                frames: vec![
                    frame(T, 10.),
                    frame(T + 60_000, 11.),
                    frame(T + 120_000, 9.),
                ],
                error: None,
            }),
        );
        s.advance(T);
        s.append(Action::Submit(vec![Spec {
            id: 1,
            batch: 1,
            etf: "TEST.SH".into(),
            code: "TEST.SH".into(),
            asset: "etf".into(),
            buy: true,
            quantity: 100,
            limit: price(10.),
            error: None,
            rule: json!({"mode":"fixed","price":10}),
        }]));
        s
    }
    #[test]
    fn minute_curve_has_mark_to_market_pnl_and_jump_rewind_are_identical() {
        let mut jump = session();
        jump.advance(T + 120_000);
        assert_eq!(
            jump.pnl_view(),
            json!([{"time":T,"pnl":0.},{"time":T+60_000,"pnl":100.},{"time":T+120_000,"pnl":-100.}])
        );
        let expected = jump.pnl_view();
        let mut stepped = session();
        for time in (T..=T + 120_000).step_by(1000) {
            stepped.advance(time);
        }
        assert_eq!(stepped.pnl_view(), expected);
        jump.advance(T + 30_000);
        assert!(
            jump.pnl_view()
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["time"].as_u64().unwrap() <= u64::from(T + 30_000))
        );
        jump.advance(T + 120_000);
        assert_eq!(jump.pnl_view(), expected);
        jump.runtime.last_prices.clear();
        assert!(jump.pnl_value().is_none());
        jump.advance(46_800_000);
        assert!(
            jump.pnl
                .keys()
                .all(|t| *t <= 41_400_000 || *t >= 46_800_000)
        );
    }
    #[test]
    fn history_sends_only_appends_and_invalidates_on_rewind_or_branch() {
        let mut s = Session::default();
        s.advance(T);
        s.runtime.logs = (0..100_000)
            .map(|i| json!({"time":T,"message":i.to_string()}))
            .collect();
        let full = s.response(&json!({"history":{}}));
        assert_eq!(full["history_mode"], "replace");
        assert_eq!(full["logs"].as_array().unwrap().len(), 100_000);
        let request = json!({"history":{"revision":s.revision,"time":T,"fills":0,"logs":100_000,"conversions":0}});
        s.runtime.logs.push(json!({"time":T,"message":"new"}));
        let delta = s.response(&request);
        assert_eq!(delta["history_mode"], "append");
        assert_eq!(delta["logs"].as_array().unwrap().len(), 1);
        assert_eq!(delta["logs"][0]["message"], "new");
        s.advance(T - 1);
        assert_eq!(s.response(&request)["history_mode"], "replace");
    }
    #[test]
    fn unchanged_orders_are_omitted_but_changed_orders_are_sent() {
        let mut s = session();
        let request = json!({"history":{"revision":s.revision,"time":T,"fills":s.runtime.fills.len(),"logs":s.runtime.logs.len(),"conversions":0,"orders":s.order_signature()}});
        let unchanged = s.response(&request);
        assert_eq!(unchanged["orders_unchanged"], true);
        assert_eq!(unchanged["orders"], json!([]));
        s.runtime.orders[0].requeues += 1;
        let changed = s.response(&request);
        assert_eq!(changed["orders_unchanged"], false);
        assert_eq!(changed["orders"].as_array().unwrap().len(), 1);
        assert_eq!(changed["orders"][0]["requeues"], 1);
    }
}
