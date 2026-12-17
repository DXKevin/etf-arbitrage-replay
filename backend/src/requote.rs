use super::*;

// Three seconds of continuous trading time, excluding lunch and overnight.
pub(super) fn deadline(time: u32) -> Option<u32> {
    let time = time.max(34_200_000);
    let time = if (41_400_000..46_800_000).contains(&time) {
        46_800_000
    } else {
        time
    };
    let mut next = time + 3_000;
    if time < 41_400_000 && next >= 41_400_000 {
        next += 5_400_000;
    }
    (next < 54_000_000).then_some(next)
}
impl Runtime {
    pub(super) fn run_requotes(&mut self, until: u32, inclusive: bool) {
        loop {
            let next = self
                .orders
                .iter()
                .filter(|o| o.active())
                .filter_map(|o| o.retry_at)
                .min();
            let Some(time) = next.filter(|t| *t < until || (inclusive && *t == until)) else {
                return;
            };
            let ids: Vec<_> = self
                .orders
                .iter()
                .filter(|o| o.active() && o.retry_at == Some(time))
                .map(|o| o.spec.id)
                .collect();
            for id in ids {
                let Some(index) = self
                    .orders
                    .iter()
                    .position(|o| o.spec.id == id && o.active() && o.retry_at == Some(time))
                else {
                    continue;
                };
                // Removing the old attempt releases its reservation and queue priority.
                // The logical order ID and cumulative fills remain stable for cycle tracking.
                let mut order = self.orders.remove(index);
                let old_limit = order.spec.limit;
                let remaining = order.spec.quantity - order.filled;
                order.spec.limit = quoted_price(
                    self.books.get(&order.spec.code).map(|(_, f)| f),
                    &order.spec.rule,
                );
                order.requeues += 1;
                order.reason.clear();
                let reason = if order.spec.buy {
                    order
                        .spec
                        .limit
                        .filter(|p| *p as u128 * remaining as u128 > self.available_cash())
                        .map(|_| "可用资金不足")
                } else {
                    (self.available(&order.spec.code) < remaining).then_some("可用持仓不足")
                };
                order.status = if let Some(reason) = reason {
                    order.reason = reason.into();
                    "已拒绝"
                } else if order.spec.limit.is_none() {
                    "等待报价"
                } else if order.filled > 0 {
                    "部分成交"
                } else {
                    "挂单"
                };
                order.retry_at = if reason.is_none() && order.spec.limit.is_some() {
                    deadline(time)
                } else {
                    None
                };
                self.logs.push(json!({"time":time,"message":format!("委托 {id} 连续 3 秒无新增成交，撤余重挂第 {} 次：剩余 {remaining} 股/份，价格 {} → {}，{}{}",order.requeues,
                    old_limit.map(|p|(p as f64/SCALE).to_string()).unwrap_or_else(||"—".into()),
                    order.spec.limit.map(|p|(p as f64/SCALE).to_string()).unwrap_or_else(||"等待报价".into()),order.status,
                    reason.map(|r|format!("，{r}")).unwrap_or_default())}));
                let code = order.spec.code.clone();
                self.orders.push(order);
                self.match_code(&code, time);
                self.tick_cycles(time);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const T: u32 = 34_200_000;
    fn frame(time: u32, last: Option<f64>, ask: f64, qty: u64) -> Frame {
        let mut asks = [Level::default(); 10];
        asks[0] = Level {
            price: price(ask).unwrap(),
            quantity: qty,
        };
        Frame {
            time,
            sequence: time as u64,
            last: last.and_then(price),
            asks,
            bids: [Level::default(); 10],
        }
    }
    fn session(frames: Vec<Frame>, fixed: Option<f64>, quantity: u64) -> Session {
        let mut s = Session::default();
        s.markets.insert(
            "ETF.SH".into(),
            Arc::new(Market {
                frames,
                error: None,
            }),
        );
        s.advance(T);
        let rule = fixed
            .map(|price| json!({"mode":"fixed","price":price}))
            .unwrap_or(json!({"mode":"latest"}));
        let limit = quoted_price(s.runtime.books.get("ETF.SH").map(|(_, f)| f), &rule);
        s.append(Action::Submit(vec![Spec {
            id: 1,
            batch: 1,
            etf: "ETF.SH".into(),
            code: "ETF.SH".into(),
            asset: "etf".into(),
            buy: true,
            quantity,
            limit,
            error: None,
            rule,
        }]));
        s
    }
    #[test]
    fn deadline_reprices_from_existing_book_without_future_prices_or_new_snapshot() {
        let mut s = session(
            vec![
                frame(T, Some(10.), 11., 100),
                frame(T + 1000, Some(11.), 11., 100),
                frame(T + 4000, Some(99.), 99., 100),
            ],
            None,
            100,
        );
        s.advance(T + 2999);
        assert_eq!(s.runtime.orders[0].filled, 0);
        assert_eq!(s.runtime.orders[0].requeues, 0);
        s.advance(T + 3000);
        assert_eq!(s.runtime.orders[0].filled, 100);
        assert_eq!(s.runtime.orders[0].requeues, 1);
        assert_eq!(s.runtime.orders[0].spec.limit, price(11.));
        assert_eq!(s.runtime.fills[0].time, T + 3000);
        assert_eq!(s.runtime.fills[0].snapshot_time, T + 1000);
        assert_eq!(s.runtime.frozen_cash(), 0);
    }
    #[test]
    fn partial_fill_resets_idle_timer_and_reprices_only_remaining_quantity() {
        let mut s = session(
            vec![
                frame(T, Some(10.), 11., 100),
                frame(T + 2000, Some(10.), 10., 20),
                frame(T + 3000, Some(12.), 12., 100),
            ],
            None,
            100,
        );
        s.advance(T + 4999);
        assert_eq!(s.runtime.orders[0].filled, 20);
        assert_eq!(s.runtime.orders[0].requeues, 0);
        s.advance(T + 5000);
        assert_eq!(s.runtime.positions["ETF.SH"], 100);
        assert_eq!(amount(s.runtime.spent), 1160.);
        assert_eq!(s.runtime.fills.last().unwrap().quantity, 80);
        assert_eq!(s.runtime.orders[0].requeues, 1);
    }
    #[test]
    fn fixed_requotes_do_not_restore_consumed_depth_and_cancel_replays_at_deadline() {
        let frames = vec![frame(T, Some(10.), 10., 5)];
        let mut jump = session(frames.clone(), Some(10.), 10);
        jump.advance(T + 9000);
        assert_eq!(jump.runtime.orders[0].requeues, 3);
        assert_eq!(jump.runtime.orders[0].filled, 5);
        assert_eq!(jump.runtime.frozen_cash(), 50_000_000);
        jump.append(Action::Cancel(1));
        assert_eq!(jump.runtime.frozen_cash(), 0);
        jump.advance(T + 12000);
        let expected = jump.view();
        jump.advance(T - 1);
        jump.advance(T + 12000);
        assert_eq!(jump.view(), expected);
        let mut step = session(frames, Some(10.), 10);
        for t in (T + 1000..=T + 9000).step_by(1000) {
            step.advance(t);
        }
        step.append(Action::Cancel(1));
        step.advance(T + 12000);
        assert_eq!(step.view(), expected);
    }
    #[test]
    fn repricing_releases_old_reservation_but_rejects_insufficient_new_funds() {
        let mut s = session(
            vec![
                frame(T, Some(10.), 11., 10),
                frame(T + 1000, Some(12.), 12., 10),
            ],
            None,
            10,
        );
        s.runtime.capital = account::Capital(110_000_000);
        s.advance(T + 3000);
        assert_eq!(s.runtime.orders[0].status, "已拒绝");
        assert_eq!(s.runtime.orders[0].reason, "可用资金不足");
        assert_eq!(s.runtime.frozen_cash(), 0);
        assert_eq!(s.runtime.spent, 0);
    }
    #[test]
    fn missing_requote_waits_for_next_valid_quote_without_reusing_old_limit() {
        let mut s = session(
            vec![
                frame(T, Some(10.), 11., 10),
                frame(T + 1000, None, 11., 10),
                frame(T + 5000, Some(11.), 11., 10),
            ],
            None,
            10,
        );
        s.advance(T + 3000);
        assert_eq!(s.runtime.orders[0].status, "等待报价");
        assert_eq!(s.runtime.frozen_cash(), 0);
        assert_eq!(s.runtime.orders[0].retry_at, None);
        s.advance(T + 5000);
        assert_eq!(s.runtime.orders[0].filled, 10);
    }
    #[test]
    fn matching_at_exact_deadline_prevents_unnecessary_requote_and_lunch_is_excluded() {
        let mut s = session(
            vec![
                frame(T, Some(10.), 11., 10),
                frame(T + 3000, Some(10.), 10., 10),
            ],
            None,
            10,
        );
        s.advance(T + 3000);
        assert_eq!(s.runtime.orders[0].filled, 10);
        assert_eq!(s.runtime.orders[0].requeues, 0);
        assert_eq!(deadline(41_399_000), Some(46_802_000));
        assert_eq!(deadline(41_397_000), Some(46_800_000));
        assert_eq!(deadline(53_998_000), None);
    }
}
