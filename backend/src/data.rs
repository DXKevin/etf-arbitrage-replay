//! 单证券、单交易日读取；保留供应商字段及 Arrow 类型，不做填充或业务归一化。
use chrono::NaiveDate;
pub use quantstone_sdk::Table;
use quantstone_sdk::{QuantStoneClient, QuantStoneError, ReadOptions};
use std::time::Duration;

#[derive(Debug, Clone, Copy)]
pub enum Market {
    Shanghai,
    Shenzhen,
}

#[derive(Debug, Clone, Copy)]
pub enum SecurityKind {
    Etf,
    Stock,
}

#[derive(Debug, thiserror::Error)]
pub enum DataError {
    #[error("证券代码须为六位数字，不带市场后缀：{0}")]
    InvalidSymbol(String),
    #[error("读取 {dataset} / {symbol} / {date} 失败：{source}")]
    Read {
        dataset: &'static str,
        symbol: String,
        date: NaiveDate,
        #[source]
        source: QuantStoneError,
    },
    #[error("没有数据：{dataset} / {symbol} / {date}")]
    Empty {
        dataset: &'static str,
        symbol: String,
        date: NaiveDate,
    },
}

/// 同步读取客户端，应在后台工作线程使用，不在异步请求处理线程直接调用。
pub struct DataReader {
    client: QuantStoneClient,
}

impl DataReader {
    pub fn new(base_url: &str) -> Result<Self, QuantStoneError> {
        Ok(Self {
            client: QuantStoneClient::with_timeout(base_url, Duration::from_secs(120))?,
        })
    }

    pub fn pcf(&self, market: Market, symbol: &str, date: NaiveDate) -> Result<Table, DataError> {
        let dataset = match market {
            Market::Shanghai => "tushare.cn.etf.etf_bs_sh_detail",
            Market::Shenzhen => "tushare.cn.etf.etf_bs_sz_detail",
        };
        self.read(dataset, "ts_code", market, symbol, date)
    }

    pub fn basket(
        &self,
        market: Market,
        symbol: &str,
        date: NaiveDate,
    ) -> Result<Table, DataError> {
        let dataset = match market {
            Market::Shanghai => "tushare.cn.etf.etf_sh_cons",
            Market::Shenzhen => "tushare.cn.etf.etf_sz_cons",
        };
        self.read(dataset, "ts_code", market, symbol, date)
    }

    pub fn depth(
        &self,
        market: Market,
        kind: SecurityKind,
        symbol: &str,
        date: NaiveDate,
    ) -> Result<Table, DataError> {
        let dataset = match (market, kind) {
            (Market::Shanghai, SecurityKind::Etf) => "zhongtai.cn.etf.l2_depth.sh",
            (Market::Shenzhen, SecurityKind::Etf) => "zhongtai.cn.etf.l2_depth.sz",
            (Market::Shanghai, SecurityKind::Stock) => "zhongtai.cn.stock.l2_depth.sh",
            (Market::Shenzhen, SecurityKind::Stock) => "zhongtai.cn.stock.l2_depth.sz",
        };
        self.read(dataset, "symbol", market, symbol, date)
    }

    fn read(
        &self,
        dataset: &'static str,
        key: &str,
        market: Market,
        symbol: &str,
        date: NaiveDate,
    ) -> Result<Table, DataError> {
        if symbol.len() != 6 || !symbol.bytes().all(|b| b.is_ascii_digit()) {
            return Err(DataError::InvalidSymbol(symbol.to_owned()));
        }
        let code = if key == "ts_code" {
            let suffix = match market {
                Market::Shanghai => "SH",
                Market::Shenzhen => "SZ",
            };
            format!("{symbol}.{suffix}")
        } else {
            symbol.to_owned()
        };
        let date_text = date.to_string();
        let options = ReadOptions::new()
            .start(&date_text)
            .end(&date_text)
            .filter(key, code);
        let table = self
            .client
            .read(dataset, &options)
            .map_err(|source| DataError::Read {
                dataset,
                symbol: symbol.to_owned(),
                date,
                source,
            })?;
        if table.is_empty() {
            return Err(DataError::Empty {
                dataset,
                symbol: symbol.to_owned(),
                date,
            });
        }
        Ok(table)
    }
}
