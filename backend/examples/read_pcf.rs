use chrono::NaiveDate;
use etf_arbitrage_replay::data::{DataReader, Market};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let market = match args.next().as_deref() {
        Some("SH") => Market::Shanghai,
        Some("SZ") => Market::Shenzhen,
        _ => return Err("用法：read_pcf <SH|SZ> <六位代码> <YYYY-MM-DD>".into()),
    };
    let symbol = args.next().ok_or("缺少证券代码")?;
    let date: NaiveDate = args.next().ok_or("缺少交易日期")?.parse()?;
    if args.next().is_some() {
        return Err("参数过多".into());
    }
    let url = std::env::var("QUANTSTONE_API_URL")?;
    let reader = DataReader::new(&url)?;
    for (name, table) in [
        ("PCF", reader.pcf(market, &symbol, date)?),
        ("篮子", reader.basket(market, &symbol, date)?),
    ] {
        println!(
            "{name}: {} 行，{} 列",
            table.num_rows(),
            table.num_columns()
        );
    }
    Ok(())
}
