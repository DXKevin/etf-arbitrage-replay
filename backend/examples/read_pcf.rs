use etf_arbitrage_replay::data::{DataReader, Market, ReadOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let market = match args.next().as_deref() {
        Some("SH") => Market::Shanghai,
        Some("SZ") => Market::Shenzhen,
        _ => return Err("用法：read_pcf <SH|SZ> <开始日期> <结束日期> [ts_code筛选条件]".into()),
    };
    let mut options = ReadOptions::new()
        .start(args.next().ok_or("缺少开始日期")?)
        .end(args.next().ok_or("缺少结束日期")?);
    if let Some(code) = args.next() {
        options = options.filter("ts_code", code);
    }
    let reader = DataReader::new(&std::env::var("QUANTSTONE_API_URL")?)?;
    for (name, table) in [
        ("PCF", reader.pcf(market, &options)?),
        ("篮子", reader.basket(market, &options)?),
    ] {
        println!(
            "{name}: {} 行，{} 列",
            table.num_rows(),
            table.num_columns()
        );
    }
    Ok(())
}
