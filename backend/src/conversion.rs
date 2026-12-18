//! Immediate simulated PCF conversion with deferred cash substitution settlement.
use super::*;

#[derive(Clone)]
pub(super) struct Conversion {
    date: String,
    deferred: Vec<settlement::Settlement>,
    id: u64,
    code: String,
    create: bool,
    units: u64,
    quantity: u64,
    stocks: Vec<(String, u64)>,
    component: f64,
    substitution: f64,
    fee: f64,
    limit: Option<u64>,
    frozen: u128,
    pub(super) error: Option<String>,
}
impl Conversion {
    pub(super) fn substitute_latest(
        &mut self,
        plan: &Plan,
        replacements: &[(String, u64, f64)],
        fees: Option<&str>,
    ) {
        if self.error.is_some() || !self.create {
            return;
        }
        for (code, quantity, latest) in replacements {
            let result = (|| -> Result<(), String> {
                let row = plan
                    .basket
                    .iter()
                    .find(|r| r["con_code"] == *code)
                    .ok_or("替代成分不在篮子中")?;
                let stock = self
                    .stocks
                    .iter_mut()
                    .find(|(c, _)| c == code)
                    .ok_or("成分没有实物交收数量")?;
                if *quantity > stock.1 {
                    return Err("替代数量超过实物交收数量".into());
                }
                let item = settlement::Settlement::latest_price(
                    row, plan, self.id, &self.code, &self.date, *quantity, *latest, fees,
                )?;
                stock.1 -= quantity;
                self.substitution += item.prepaid;
                self.frozen += item.frozen();
                self.deferred.push(item);
                Ok(())
            })();
            if let Err(error) = result {
                self.error = Some(error);
                return;
            }
        }
        self.stocks.retain(|(_, q)| *q > 0);
    }

    pub(super) fn prepare(
        id: u64,
        code: &str,
        create: bool,
        units: u64,
        plan: &Plan,
        base: &str,
        date: &str,
        time: u32,
        fees: Option<&str>,
    ) -> Self {
        let mut spec = Self {
            date: date.into(),
            deferred: vec![],
            id,
            code: code.into(),
            create,
            units,
            quantity: 0,
            stocks: vec![],
            component: 0.,
            substitution: 0.,
            fee: 0.,
            limit: None,
            frozen: 0,
            error: None,
        };
        spec.error = (|| -> Result<(), String> {
            if !continuous(time) {
                return Err("当前不在申赎模拟交易时段".into());
            }
            spec.quantity = plan
                .unit
                .checked_mul(units)
                .filter(|q| *q > 0)
                .ok_or("无效申赎数量")?;
            let status = plan.pcf["creation_redemption"].as_str().unwrap_or("");
            let allowed = status == "申购和赎回皆允许"
                || status
                    == if create {
                        "仅允许申购"
                    } else {
                        "仅允许赎回"
                    };
            if !allowed {
                return Err(format!("PCF 不允许本方向申赎：{status}"));
            }
            spec.component = number(&plan.pcf, "estimated_cash_component")
                .ok_or("缺少盘前预估现金差额")?
                * units as f64;
            spec.limit = number(
                &plan.pcf,
                if create {
                    "creation_limit"
                } else {
                    "redemption_limit"
                },
            )
            .filter(|v| *v > 0.)
            .map(|v| v as u64);
            if plan.basket.is_empty() {
                return Err("缺少当日申赎篮子".into());
            }
            let mut stocks = BTreeMap::new();
            for row in &plan.basket {
                let flag = row["sub_flag"].as_str().unwrap_or("");
                if flag.ends_with("必须") {
                    let cash = number(row, if create { "sub_cc" } else { "red_cc" })
                        .or_else(|| number(row, "sca"))
                        .filter(|v| *v >= 0.)
                        .ok_or("缺少必须现金替代金额")?;
                    spec.substitution += cash * units as f64;
                } else if flag.ends_with("退补") {
                    let item = settlement::Settlement::prepare(
                        row, plan, id, code, date, create, units, fees,
                    )?;
                    spec.substitution += item.prepaid;
                    spec.frozen += item.frozen();
                    spec.deferred.push(item);
                } else if number(row, "qty") != Some(0.) {
                    if !["允许", "禁止"].contains(&flag) {
                        return Err(format!("现金替代标志“{flag}”的交收尚未接入"));
                    }
                    let symbol = string(row, "con_code")?;
                    let qty = integer(row, "qty")?
                        .checked_mul(units)
                        .ok_or("篮子数量溢出")?;
                    let total = stocks.entry(symbol.to_string()).or_insert(0_u64);
                    *total = total.checked_add(qty).ok_or("篮子数量溢出")?;
                }
            }
            spec.stocks = stocks.into_iter().collect();
            if let Some(config) = fees.filter(|config| !config.trim().is_empty()) {
                spec.fee =
                    crate::iopv::conversion_fee(base, date, code, time, units, create, config)?;
            }
            if ![spec.component, spec.substitution, spec.fee]
                .into_iter()
                .all(f64::is_finite)
            {
                return Err("申赎金额无效".into());
            }
            Ok(())
        })()
        .err();
        spec
    }
}
impl Runtime {
    pub(super) fn convert(&mut self, spec: &Conversion, time: u32) {
        let direction = if spec.create { "申购" } else { "赎回" };
        let inputs = if spec.create {
            spec.stocks.clone()
        } else {
            vec![(spec.code.clone(), spec.quantity)]
        };
        let outputs = if spec.create {
            vec![(spec.code.clone(), spec.quantity)]
        } else {
            spec.stocks.clone()
        };
        let requested_cash =
            (spec.component + spec.substitution) * if spec.create { -1. } else { 1. } - spec.fee;
        let reason = spec
            .error
            .clone()
            .or_else(|| {
                inputs
                    .iter()
                    .find(|(code, qty)| self.available(code) < *qty)
                    .map(|(code, qty)| {
                        format!(
                            "{code} 可用持仓不足：需要 {qty}，可用 {}",
                            self.available(code)
                        )
                    })
            })
            .or_else(|| {
                outputs
                    .iter()
                    .find(|(code, qty)| {
                        self.positions
                            .get(code)
                            .copied()
                            .unwrap_or(0)
                            .checked_add(*qty)
                            .is_none()
                    })
                    .map(|_| "转换后持仓数量溢出".into())
            })
            .or_else(|| {
                let completed: u128 = self
                    .conversions
                    .iter()
                    .filter(|r| {
                        r["date"] == spec.date
                            && r["code"] == spec.code
                            && r["direction"] == direction
                            && r["status"] == "已完成"
                    })
                    .map(|r| r["quantity"].as_u64().unwrap() as u128)
                    .sum();
                spec.limit
                    .filter(|limit| completed + spec.quantity as u128 > *limit as u128)
                    .map(|_| "本回放账户累计申赎份额超过 PCF 上限".into())
            });
        let reason = reason.or_else(|| {
            (((-requested_cash).max(0.) * SCALE).round() as u128 + spec.frozen
                > self.available_cash() + (requested_cash.max(0.) * SCALE).round() as u128)
                .then(|| "可用资金不足，无法支付申赎现金及费用".into())
        });
        let success = reason.is_none();
        let cash = if success {
            (spec.component + spec.substitution) * if spec.create { -1. } else { 1. } - spec.fee
        } else {
            0.
        };
        if success {
            self.settlements.extend(spec.deferred.clone());
            // Validate every input first. A failed conversion must not consume a partial basket.
            for (code, qty) in &inputs {
                *self.positions.entry(code.clone()).or_default() -= qty;
            }
            for (code, qty) in &outputs {
                *self.positions.entry(code.clone()).or_default() += qty;
            }
            let money = (cash.abs() * SCALE).round() as u128;
            if cash < 0. {
                self.spent += money;
            } else {
                self.received += money;
            }
        }
        let status = if success { "已完成" } else { "已拒绝" };
        self.logs.push(json!({"time":time,"message":format!("{direction} {}：{} 份，{status}{}",spec.code,spec.quantity,reason.as_ref().map(|r|format!("，{r}")).unwrap_or_default())}));
        self.conversions.push(json!({"id":spec.id,"date":spec.date,"time":time,"code":spec.code,"direction":direction,"units":spec.units,"quantity":spec.quantity,"cash_component":if success {spec.component}else{0.},"substitution_cash":if success {spec.substitution}else{0.},"fee":if success {spec.fee}else{0.},"cash_flow":cash,"status":status,"reason":reason.unwrap_or_default()}));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const T: u32 = 34_200_000;
    fn plan() -> Plan {
        Plan {
            unit: 100,
            stocks: vec![("A.SH".into(), 10), ("B.SH".into(), 20)],
            pcf: json!({"creation_redemption":"申购和赎回皆允许","estimated_cash_component":-5,"creation_limit":0,"redemption_limit":0}),
            basket: vec![
                json!({"con_code":"A.SH","qty":10,"sub_flag":"允许"}),
                json!({"con_code":"B.SH","qty":20,"sub_flag":"禁止"}),
                json!({"con_code":"C.SZ","qty":500,"sub_flag":"必须","sub_cc":12,"red_cc":9}),
            ],
        }
    }
    fn conversion(id: u64, create: bool, units: u64, plan: &Plan) -> Conversion {
        Conversion::prepare(
            id,
            "TEST.SH",
            create,
            units,
            plan,
            "test",
            "2025-11-13",
            T,
            None,
        )
    }
    #[test]
    fn conversion_cannot_spend_reserved_cash_and_pending_settlement_is_unpriced() {
        let p = plan();
        let mut r = Runtime::default();
        r.capital = super::super::account::Capital(7_000_000);
        r.positions
            .extend([("A.SH".into(), 10), ("B.SH".into(), 20)]);
        r.apply(&Command {
            time: T,
            action: Action::Submit(vec![Spec {
                id: 10,
                batch: 10,
                etf: "X.SH".into(),
                code: "X.SH".into(),
                asset: "etf".into(),
                buy: true,
                quantity: 1,
                limit: price(1.),
                error: None,
                rule: Value::Null,
            }]),
        });
        let positions = r.positions.clone();
        r.convert(&conversion(1, true, 1, &p), T);
        assert_eq!(r.positions, positions);
        assert_eq!(r.spent, 0);
        assert_eq!(r.conversions[0]["status"], "已拒绝");
        assert_eq!(
            r.account_view()["pending_settlements"]
                .as_array()
                .unwrap()
                .len(),
            0
        );
        r.apply(&Command {
            time: T,
            action: Action::Cancel(10),
        });
        r.convert(&conversion(2, true, 1, &p), T);
        let a = r.account_view();
        assert_eq!(a["cash_balance"], 0.);
        assert_eq!(a["pending_settlements"][0]["estimated_cash_component"], -5.);
        assert!(a["pending_settlements"][0]["cash_adjustment"].is_null());
    }
    #[test]
    fn converts_scaled_physical_basket_and_directional_fixed_cash_atomically() {
        let p = plan();
        let mut r = Runtime::default();
        r.positions
            .extend([("A.SH".into(), 20), ("B.SH".into(), 40)]);
        r.convert(&conversion(1, true, 2, &p), T);
        assert_eq!(r.positions["TEST.SH"], 200);
        assert_eq!(r.positions["A.SH"], 0);
        assert_eq!(r.positions["B.SH"], 0);
        assert!(!r.positions.contains_key("C.SZ"));
        assert_eq!(amount(r.spent), 14.); // 2 * (-5 + 12), not fixed cash * stock quantity.
        r.convert(&conversion(2, false, 2, &p), T);
        assert_eq!(r.positions["TEST.SH"], 0);
        assert_eq!(r.positions["A.SH"], 20);
        assert_eq!(r.positions["B.SH"], 40);
        assert_eq!(amount(r.received), 8.); // 2 * (-5 + 9).
        assert_eq!(r.conversions[1]["status"], "已完成");
    }
    #[test]
    fn rejects_missing_or_frozen_holdings_without_partial_mutation() {
        let p = plan();
        let mut r = Runtime::default();
        r.positions
            .extend([("A.SH".into(), 10), ("B.SH".into(), 19)]);
        let before = r.positions.clone();
        r.convert(&conversion(1, true, 1, &p), T);
        assert_eq!(before, r.positions);
        assert_eq!(r.spent, 0);
        assert_eq!(r.conversions[0]["status"], "已拒绝");
        r.positions.insert("TEST.SH".into(), 100);
        r.apply(&Command {
            time: T,
            action: Action::Submit(vec![Spec {
                id: 2,
                batch: 2,
                etf: "TEST.SH".into(),
                code: "TEST.SH".into(),
                asset: "etf".into(),
                buy: false,
                quantity: 1,
                limit: price(10.),
                error: None,
                rule: Value::Null,
            }]),
        });
        r.convert(&conversion(3, false, 1, &p), T);
        assert_eq!(r.positions["TEST.SH"], 100);
        assert_eq!(r.conversions[1]["status"], "已拒绝");
        r.apply(&Command {
            time: T,
            action: Action::Cancel(2),
        });
        r.convert(&conversion(4, false, 1, &p), T);
        assert_eq!(r.positions["TEST.SH"], 0);
    }
    #[test]
    fn checks_status_basket_cash_limit_and_negative_cash_signs() {
        let mut p = plan();
        p.pcf["creation_redemption"] = json!("仅允许赎回");
        assert!(conversion(1, true, 1, &p).error.is_some());
        assert!(conversion(1, false, 1, &p).error.is_none());
        p.pcf["creation_redemption"] = json!("申购和赎回皆允许");
        p.basket[0]["sub_flag"] = json!("退补");
        assert!(conversion(1, true, 1, &p).error.is_some());
        p = plan();
        p.basket[2]["sub_cc"] = Value::Null;
        assert!(conversion(1, true, 1, &p).error.is_some());
        p = plan();
        p.basket.clear();
        assert!(conversion(1, false, 1, &p).error.is_some());
        p = plan();
        p.pcf["redemption_limit"] = json!(100);
        let mut r = Runtime::default();
        r.positions.insert("TEST.SH".into(), 200);
        r.convert(&conversion(1, false, 1, &p), T);
        r.convert(&conversion(2, false, 1, &p), T);
        assert_eq!(r.positions["TEST.SH"], 100);
        assert_eq!(r.conversions[1]["status"], "已拒绝");
        p = plan();
        p.pcf["estimated_cash_component"] = json!(-20);
        r = Runtime::default();
        r.positions.insert("TEST.SH".into(), 100);
        r.convert(&conversion(3, false, 1, &p), T);
        assert_eq!(amount(r.spent), 11.);
        r.convert(&conversion(4, true, 1, &p), T);
        assert_eq!(amount(r.received), 8.);
    }
    #[test]
    fn conversion_fixed_fee_is_charged_and_preserved_in_the_command() {
        assert!(
            Conversion::prepare(
                1,
                "TEST.SH",
                true,
                1,
                &plan(),
                "test",
                "2025-11-13",
                T,
                Some("")
            )
            .error
            .is_none()
        );
        let config = json!({"stock_buy":0,"stock_sell":0,"stamp":0,"etf_buy":0,"etf_sell":0,"creation":2,"redemption":3,"creation_mode":"unit","redemption_mode":"unit"}).to_string();
        let spec = Conversion::prepare(
            1,
            "TEST.SH",
            true,
            2,
            &plan(),
            "test",
            "2025-11-13",
            T,
            Some(&config),
        );
        assert!(spec.error.is_none());
        let mut r = Runtime::default();
        r.positions
            .extend([("A.SH".into(), 20), ("B.SH".into(), 40)]);
        r.convert(&spec, T);
        assert_eq!(amount(r.spent), 18.);
        assert_eq!(r.conversions[0]["fee"], 4.);
    }
    #[test]
    fn api_conversion_is_idempotent_and_rewind_rebuilds_then_branches() {
        let key = "conversion-test/session/2025-11-13";
        let mut s = Session::default();
        let mut p = plan();
        p.basket = vec![json!({"sub_flag":"必须","sca":10})];
        // This test exercises conversion replay, independently of external market loading.
        s.markets
            .insert("TEST.SH".into(), Arc::new(Market::default()));
        for (code, _) in &p.stocks {
            s.markets.insert(code.clone(), Arc::new(Market::default()));
        }
        s.plans.insert("TEST.SH".into(), p);
        SESSIONS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .insert(key.into(), Arc::new(Mutex::new(s)));
        let mut req = json!({"session":"session","date":"2025-11-13","time":T,"action":"convert","request_id":"a","code":"TEST.SH","direction":"申购","units":2});
        let initial = handle("conversion-test", req.clone()).unwrap();
        assert_eq!(initial["positions"][0]["quantity"], 200);
        assert_eq!(initial, handle("conversion-test", req.clone()).unwrap());
        req["time"] = json!(T + 1000);
        req["direction"] = json!("赎回");
        req["request_id"] = json!("b");
        let converted = handle("conversion-test", req.clone()).unwrap();
        assert_eq!(converted["positions"], json!([]));
        req["action"] = json!("advance");
        req["time"] = json!(T - 1);
        let rewind = handle("conversion-test", req.clone()).unwrap();
        assert_eq!(rewind["conversions"], json!([]));
        req["time"] = json!(T + 1000);
        assert_eq!(handle("conversion-test", req.clone()).unwrap(), converted);
        req["time"] = json!(T + 500);
        req["action"] = json!("convert");
        req["request_id"] = json!("c");
        req["units"] = json!(1);
        handle("conversion-test", req.clone()).unwrap();
        req["time"] = json!(T + 2000);
        req["action"] = json!("advance");
        let branch = handle("conversion-test", req).unwrap();
        assert_eq!(branch["positions"][0]["quantity"], 100);
        assert_eq!(branch["conversions"].as_array().unwrap().len(), 2);
    }
}

#[cfg(test)]
mod refundable_tests {
    use super::*;
    #[test]
    fn refundable_stocks_never_enter_physical_positions_and_failure_posts_nothing() {
        let p = Plan {
            unit: 100,
            stocks: vec![],
            pcf: json!({"creation_redemption":"申购和赎回皆允许","estimated_cash_component":0,"settlement_date":"2025-11-17"}),
            basket: vec![
                json!({"con_code":"302132.SZ","qty":100,"sub_flag":"深市或京市退补","sca":8089,"cpr":10,"rdr":5}),
            ],
        };
        let spec = Conversion::prepare(
            1,
            "510300.SH",
            true,
            2,
            &p,
            "test",
            "2025-11-13",
            34_200_000,
            None,
        );
        assert!(spec.error.is_none());
        assert!(spec.stocks.is_empty());
        let mut r = Runtime::default();
        r.capital = account::Capital(1);
        r.convert(&spec, 34_200_000);
        assert!(r.settlements.is_empty());
        assert!(r.positions.is_empty());
        r.capital = account::Capital::default();
        r.convert(&spec, 34_200_000);
        assert_eq!(r.positions["510300.SH"], 200);
        assert!(!r.positions.contains_key("302132.SZ"));
        assert_eq!(amount(r.spent), 16178.);
        assert_eq!(amount(r.frozen_cash()), 1617.8);
        assert_eq!(r.settlements.len(), 1);
        let redemption = Conversion::prepare(
            2,
            "510300.SH",
            false,
            2,
            &p,
            "test",
            "2025-11-13",
            34_200_001,
            None,
        );
        r.convert(&redemption, 34_200_001);
        assert_eq!(r.positions["510300.SH"], 0);
        assert_eq!(amount(r.received), 16178.);
        assert_eq!(amount(r.frozen_cash()), 2426.7);
        assert_eq!(r.settlements.len(), 2);
    }
}
