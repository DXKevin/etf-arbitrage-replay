//! 按数据集调用 QuantStone SDK，原样传递查询条件和结果。
use quantstone_sdk::QuantStoneClient;
pub use quantstone_sdk::{QuantStoneError, ReadOptions, Table};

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

pub struct DataReader {
    client: QuantStoneClient,
}

impl DataReader {
    pub fn new(base_url: &str) -> Result<Self, QuantStoneError> {
        Ok(Self {
            client: QuantStoneClient::new(base_url)?,
        })
    }

    pub fn pcf(&self, market: Market, options: &ReadOptions) -> Result<Table, QuantStoneError> {
        let dataset = match market {
            Market::Shanghai => "tushare.cn.etf.etf_bs_sh_detail",
            Market::Shenzhen => "tushare.cn.etf.etf_bs_sz_detail",
        };
        self.client.read(dataset, options)
    }

    pub fn basket(&self, market: Market, options: &ReadOptions) -> Result<Table, QuantStoneError> {
        let dataset = match market {
            Market::Shanghai => "tushare.cn.etf.etf_sh_cons",
            Market::Shenzhen => "tushare.cn.etf.etf_sz_cons",
        };
        self.client.read(dataset, options)
    }

    pub fn depth(
        &self,
        market: Market,
        kind: SecurityKind,
        options: &ReadOptions,
    ) -> Result<Table, QuantStoneError> {
        let dataset = match (market, kind) {
            (Market::Shanghai, SecurityKind::Etf) => "zhongtai.cn.etf.l2_depth.sh",
            (Market::Shenzhen, SecurityKind::Etf) => "zhongtai.cn.etf.l2_depth.sz",
            (Market::Shanghai, SecurityKind::Stock) => "zhongtai.cn.stock.l2_depth.sh",
            (Market::Shenzhen, SecurityKind::Stock) => "zhongtai.cn.stock.l2_depth.sz",
        };
        self.client.read(dataset, options)
    }
}
