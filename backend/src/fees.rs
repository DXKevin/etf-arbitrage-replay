use super::iopv::number;
use serde_json::{Value, json};

const KEYS: [&str; 7] = [
    "stock_buy",
    "stock_sell",
    "stamp",
    "etf_buy",
    "etf_sell",
    "creation",
    "redemption",
];
pub fn apply(row: &mut Value, config: &str) -> Result<(), String> {
    let settings: Value = serde_json::from_str(config).map_err(|_| "费用配置格式错误")?;
    let mut rates = [0.; 7];
    for (index, key) in KEYS.iter().enumerate() {
        rates[index] = number(&settings, key)
            .filter(|v| *v >= 0.)
            .ok_or_else(|| format!("费用参数 {key} 必须为非负数"))?;
    }
    let mode = |key: &str| -> Result<&str, String> {
        match settings[key].as_str().unwrap_or("rate") {
            "rate" => Ok("rate"),
            "unit" => Ok("unit"),
            _ => Err("申赎费计费方式无效".into()),
        }
    };
    let creation_mode = mode("creation_mode")?;
    let redemption_mode = mode("redemption_mode")?;
    let quantity = number(row, "order_quantity");
    let units = number(row, "order_units");
    let stock = number(row, "physical_basket_value")
        .zip(units)
        .map(|(v, u)| v * u);
    let value = number(row, "calculated_iopv")
        .zip(quantity)
        .map(|(v, q)| v * q);
    let etf_buy = number(row, "offer_price_1")
        .zip(quantity)
        .map(|(p, q)| p * q);
    let etf_sell = number(row, "bid_price_1").zip(quantity).map(|(p, q)| p * q);
    let charge = |base: Option<f64>, rate: f64| {
        if rate == 0. {
            Some(0.)
        } else {
            base.map(|v| v * rate / 10_000.)
        }
    };
    let conversion = |mode: &str, rate: f64| {
        if mode == "unit" {
            units.map(|u| u * rate)
        } else {
            charge(value, rate)
        }
    };
    let stock_buy_fee = charge(stock, rates[0]);
    let stock_sell_fee = charge(stock, rates[1]);
    let stamp = charge(stock, rates[2]);
    let etf_buy_fee = charge(etf_buy, rates[3]);
    let etf_sell_fee = charge(etf_sell, rates[4]);
    let creation = conversion(creation_mode, rates[5]);
    let redemption = conversion(redemption_mode, rates[6]);
    let premium: Option<f64> = [stock_buy_fee, etf_sell_fee, creation].into_iter().sum();
    let discount: Option<f64> = [etf_buy_fee, redemption, stock_sell_fee, stamp]
        .into_iter()
        .sum();
    for (key, value) in [
        ("fee_stock_buy", stock_buy_fee),
        ("fee_stock_sell", stock_sell_fee),
        ("fee_stamp", stamp),
        ("fee_etf_buy", etf_buy_fee),
        ("fee_etf_sell", etf_sell_fee),
        ("fee_creation", creation),
        ("fee_redemption", redemption),
        ("order_premium_fees", premium),
        ("order_discount_fees", discount),
        (
            "order_premium_net_profit",
            number(row, "order_premium_profit")
                .zip(premium)
                .map(|(p, f)| p - f),
        ),
        (
            "order_discount_net_profit",
            number(row, "order_discount_profit")
                .zip(discount)
                .map(|(p, f)| p - f),
        ),
    ] {
        row[key] = json!(value);
    }
    row["fee_config"] = json!(config);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn config() -> String {
        json!({"stock_buy":1,"stock_sell":2,"stamp":5,"etf_buy":3,"etf_sell":4,"creation":5,"redemption":6,"creation_mode":"unit","redemption_mode":"rate"}).to_string()
    }
    #[test]
    fn fees_follow_direction_units_and_physical_basket() {
        let mut row = json!({"order_quantity":2000,"order_units":2,"physical_basket_value":800.,"basket_value":1000.,"calculated_iopv":1.1,"bid_price_1":1.2,"offer_price_1":1.3,"order_premium_profit":200.,"order_discount_profit":-400.});
        apply(&mut row, &config()).unwrap();
        assert_eq!(row["fee_stock_buy"], 0.16);
        assert_eq!(row["fee_creation"], 10.);
        assert_eq!(row["order_premium_fees"], 11.12);
        assert!((row["order_discount_fees"].as_f64().unwrap() - 3.22).abs() < 1e-10);
        assert!((row["order_premium_net_profit"].as_f64().unwrap() - 188.88).abs() < 1e-10);
        row["offer_price_1"] = Value::Null;
        apply(&mut row, &config()).unwrap();
        assert!(row["order_discount_fees"].is_null());
        assert!(row["order_premium_fees"].is_number());
        assert!(apply(&mut row, "{}").is_err());
    }
}
