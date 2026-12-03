//! 报价单导入的表头列映射（D-E5 / F-11 / R-05）。
//!
//! 只按**精确别名**匹配列语义，绝不按列序号硬编码、绝不子串/模糊回退。
//! 7 列与 8 列两种报价单共用 7 个必需列；「附加渠道价格列」在 8 列布局中
//! 可选出现，在 7 列布局中必须为 `None`。别名 0 命中或 2 命中一律返回
//! [`IngestError::UnknownColumn`]，由调用方显式处理，不得静默取错价格列。
//!
//! R-03：本模块不含任何厂商品牌 / 域名 / 具体型号字面；别名均为通用列名
//! 或中性语义名，业务取值只来自用户提供的报价单文件。

use std::fmt;

/// 报价单列的业务语义（中性命名）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SemanticColumn {
    /// 产品型号。
    Model,
    /// 产品系列。
    Series,
    /// 用户参考价：固定映射到「单价」，不可切换（B-03）。
    UserPrice,
    /// 成本价：候选为工程商参考价或普通渠道参考价。
    CostPrice,
    /// 产品描述（只作文本展示，不作参数证据，R-04）。
    Description,
    /// 类别。
    Category,
    /// 最小提货量。
    MinOrder,
    /// 8 列布局额外出现的渠道价格列；7 列布局中缺席。
    ChannelPrice,
}

impl SemanticColumn {
    /// 两种报价单布局都必须存在的 7 列。
    pub const REQUIRED: [SemanticColumn; 7] = [
        SemanticColumn::Model,
        SemanticColumn::Series,
        SemanticColumn::UserPrice,
        SemanticColumn::CostPrice,
        SemanticColumn::Description,
        SemanticColumn::Category,
        SemanticColumn::MinOrder,
    ];

    /// 语义列的中性名字，用于错误信息与审计。
    pub fn name(self) -> &'static str {
        match self {
            SemanticColumn::Model => "model",
            SemanticColumn::Series => "series",
            SemanticColumn::UserPrice => "user_price",
            SemanticColumn::CostPrice => "cost_price",
            SemanticColumn::Description => "description",
            SemanticColumn::Category => "category",
            SemanticColumn::MinOrder => "min_order",
            SemanticColumn::ChannelPrice => "channel_price",
        }
    }

    /// 精确别名表。匹配使用完整字符串相等，**不做**包含/前缀/模糊匹配。
    ///
    /// 成本价的两个别名均来自 D-009；「核心分销渠道参考价」不是成本价别名，
    /// 单独映射为 [`SemanticColumn::ChannelPrice`]，避免误绑（F-11）。
    pub fn aliases(self) -> &'static [&'static str] {
        match self {
            SemanticColumn::Model => &["产品型号", "model"],
            SemanticColumn::Series => &["产品系列", "series"],
            SemanticColumn::UserPrice => &["用户参考价", "user_price"],
            SemanticColumn::CostPrice => &[
                "工程商参考价",
                "普通渠道参考价",
                "cost_price",
            ],
            SemanticColumn::Description => &["产品描述", "description"],
            SemanticColumn::Category => &["类别", "category"],
            SemanticColumn::MinOrder => &["最小提货量", "min_order"],
            SemanticColumn::ChannelPrice => &["核心分销渠道参考价", "channel_price"],
        }
    }
}

/// 列映射失败的具体原因。所有原因都归入 [`IngestError::UnknownColumn`]，
/// 以保证「0 命中 / 2 命中」都有明确、可机检的错误，而非静默回退。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnknownColumnReason {
    /// 表头字符串在全部别名表中 0 命中。
    NoAliasMatch { header: String },
    /// 一个表头同时命中多个语义列，无法确定唯一归属。
    AmbiguousAlias {
        header: String,
        semantics: Vec<&'static str>,
    },
    /// 必需语义列没有任何表头命中（别名 0 命中）。
    MissingRequired { semantic: &'static str },
    /// 同一语义列被两个不同表头命中（别名 2 命中）。
    DuplicateSemantic {
        semantic: &'static str,
        first: usize,
        second: usize,
    },
}

/// 导入阶段错误。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IngestError {
    /// 列别名无法唯一确定；禁止模糊回退。
    UnknownColumn { reason: UnknownColumnReason },
    /// 表头列数不是支持的 7 列 / 8 列布局。
    UnsupportedLayout { column_count: usize },
}

impl fmt::Display for IngestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            IngestError::UnknownColumn { reason } => match reason {
                UnknownColumnReason::NoAliasMatch { header } => {
                    write!(f, "UnknownColumn: 表头 `{header}` 别名 0 命中，禁止模糊匹配")
                }
                UnknownColumnReason::AmbiguousAlias { header, semantics } => write!(
                    f,
                    "UnknownColumn: 表头 `{header}` 命中多个语义列 {}，无法确定唯一列",
                    semantics.join(", ")
                ),
                UnknownColumnReason::MissingRequired { semantic } => write!(
                    f,
                    "UnknownColumn: 必需语义列 `{semantic}` 别名 0 命中"
                ),
                UnknownColumnReason::DuplicateSemantic {
                    semantic,
                    first,
                    second,
                } => write!(
                    f,
                    "UnknownColumn: 语义列 `{semantic}` 同时命中第 {first} 与第 {second} 列"
                ),
            },
            IngestError::UnsupportedLayout { column_count } => {
                write!(
                    f,
                    "UnsupportedLayout: 表头 {column_count} 列，仅支持 7 列或 8 列报价单"
                )
            }
        }
    }
}

impl std::error::Error for IngestError {}

/// 7 列 / 8 列表头到列下标的映射；下标为 0 基。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnMap {
    pub model: usize,
    pub series: usize,
    pub user_price: usize,
    pub cost_price: usize,
    pub description: usize,
    pub category: usize,
    pub min_order: usize,
    /// 仅 8 列布局存在；7 列布局固定为 `None`。
    pub channel_price: Option<usize>,
    pub column_count: usize,
}

impl ColumnMap {
    /// 返回布局名，便于审计日志区分两种报价单。
    pub fn layout(&self) -> &'static str {
        if self.channel_price.is_some() {
            "8-column"
        } else {
            "7-column"
        }
    }
}

/// 按精确别名把表头映射为 [`ColumnMap`]。
///
/// # Errors
/// - 列数不是 7 / 8 → [`IngestError::UnsupportedLayout`]。
/// - 任一表头 0 命中、多个语义命中，或必需列缺失 / 重复 →
///   [`IngestError::UnknownColumn`]。
pub fn map_columns(headers: &[&str]) -> Result<ColumnMap, IngestError> {
    if headers.len() != 7 && headers.len() != 8 {
        return Err(IngestError::UnsupportedLayout {
            column_count: headers.len(),
        });
    }

    let mut slots: [Option<usize>; 8] = [None; 8];
    let all = [
        SemanticColumn::Model,
        SemanticColumn::Series,
        SemanticColumn::UserPrice,
        SemanticColumn::CostPrice,
        SemanticColumn::Description,
        SemanticColumn::Category,
        SemanticColumn::MinOrder,
        SemanticColumn::ChannelPrice,
    ];

    for (index, raw_header) in headers.iter().enumerate() {
        let header = raw_header.trim();
        let mut matched: Vec<SemanticColumn> = Vec::new();
        for semantic in all {
            if semantic.aliases().iter().any(|alias| *alias == header) {
                matched.push(semantic);
            }
        }
        match matched.len() {
            0 => {
                return Err(IngestError::UnknownColumn {
                    reason: UnknownColumnReason::NoAliasMatch {
                        header: header.to_owned(),
                    },
                })
            }
            1 => {
                let semantic = matched[0];
                let slot = semantic as usize;
                if let Some(first) = slots[slot] {
                    return Err(IngestError::UnknownColumn {
                        reason: UnknownColumnReason::DuplicateSemantic {
                            semantic: semantic.name(),
                            first,
                            second: index,
                        },
                    });
                }
                slots[slot] = Some(index);
            }
            _ => {
                return Err(IngestError::UnknownColumn {
                    reason: UnknownColumnReason::AmbiguousAlias {
                        header: header.to_owned(),
                        semantics: matched.iter().map(|item| item.name()).collect(),
                    },
                })
            }
        }
    }

    let mut required = Vec::with_capacity(7);
    for semantic in SemanticColumn::REQUIRED {
        let slot = slots[semantic as usize].ok_or_else(|| IngestError::UnknownColumn {
            reason: UnknownColumnReason::MissingRequired {
                semantic: semantic.name(),
            },
        })?;
        required.push(slot);
    }

    // REQUIRED 顺序与下方解构顺序一致，由测试 column_map_7col / _8col 锁定。
    Ok(ColumnMap {
        model: required[0],
        series: required[1],
        user_price: required[2],
        cost_price: required[3],
        description: required[4],
        category: required[5],
        min_order: required[6],
        channel_price: slots[SemanticColumn::ChannelPrice as usize],
        column_count: headers.len(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 7 列布局：缺少 channel_price，其余 7 列按语义名映射。
    #[test]
    fn column_map_7col() {
        let headers = [
            "产品型号",
            "产品系列",
            "用户参考价",
            "最小提货量",
            "工程商参考价",
            "产品描述",
            "类别",
        ];
        let map = map_columns(&headers).expect("7 列必须映射成功");
        assert_eq!(map.model, 0);
        assert_eq!(map.series, 1);
        assert_eq!(map.user_price, 2);
        assert_eq!(map.min_order, 3);
        assert_eq!(map.cost_price, 4);
        assert_eq!(map.description, 5);
        assert_eq!(map.category, 6);
        assert_eq!(map.channel_price, None);
        assert_eq!(map.column_count, 7);
        assert_eq!(map.layout(), "7-column");
    }

    /// 8 列布局：多出的渠道价格列只进 channel_price，不改变 cost_price。
    #[test]
    fn column_map_8col() {
        let headers = [
            "产品型号",
            "产品系列",
            "用户参考价",
            "最小提货量",
            "核心分销渠道参考价",
            "工程商参考价",
            "产品描述",
            "类别",
        ];
        let map = map_columns(&headers).expect("8 列必须映射成功");
        assert_eq!(map.model, 0);
        assert_eq!(map.series, 1);
        assert_eq!(map.user_price, 2);
        assert_eq!(map.min_order, 3);
        assert_eq!(map.channel_price, Some(4));
        assert_eq!(map.cost_price, 5);
        assert_eq!(map.description, 6);
        assert_eq!(map.category, 7);
        assert_eq!(map.column_count, 8);
        assert_eq!(map.layout(), "8-column");
    }

    /// 别名 0 命中必须明确报错；禁止把「渠道参考价」模糊绑到成本价。
    #[test]
    fn alias_zero_miss_errors() {
        let fuzzy_headers = [
            "产品型号",
            "产品系列",
            "用户参考价",
            "最小提货量",
            "渠道参考价",
            "产品描述",
            "类别",
        ];
        let error = map_columns(&fuzzy_headers).expect_err("模糊表头必须报错");
        assert_eq!(
            error,
            IngestError::UnknownColumn {
                reason: UnknownColumnReason::NoAliasMatch {
                    header: "渠道参考价".to_owned(),
                },
            }
        );

        let mut unknown_headers = fuzzy_headers;
        unknown_headers[4] = "工程商参考价";
        unknown_headers[6] = "未登记列";
        let unknown = map_columns(&unknown_headers).expect_err("未知表头必须报错");
        assert!(matches!(unknown, IngestError::UnknownColumn { .. }));

        let no_cost = [
            "产品型号",
            "产品系列",
            "用户参考价",
            "最小提货量",
            "产品描述",
            "类别",
            "核心分销渠道参考价",
        ];
        let absent = map_columns(&no_cost).expect_err("必需列缺失必须报错");
        assert_eq!(
            absent,
            IngestError::UnknownColumn {
                reason: UnknownColumnReason::MissingRequired {
                    semantic: "cost_price",
                },
            }
        );
    }

    /// 成本价两个别名同时出现属于 2 命中，必须报错而非取第一列。
    #[test]
    fn alias_two_hits_error() {
        let headers = [
            "产品型号",
            "产品系列",
            "用户参考价",
            "最小提货量",
            "工程商参考价",
            "普通渠道参考价",
            "产品描述",
            "类别",
        ];
        let error = map_columns(&headers).expect_err("成本价 2 命中必须报错");
        assert_eq!(
            error,
            IngestError::UnknownColumn {
                reason: UnknownColumnReason::DuplicateSemantic {
                    semantic: "cost_price",
                    first: 4,
                    second: 5,
                },
            }
        );
    }

    /// 中性英文语义名可用于规范化后的表头。
    #[test]
    fn english_semantic_aliases() {
        let headers = [
            "model",
            "series",
            "user_price",
            "min_order",
            "cost_price",
            "description",
            "category",
        ];
        let map = map_columns(&headers).expect("中性语义名必须映射成功");
        assert_eq!(map.user_price, 2);
        assert_eq!(map.cost_price, 4);
    }

    /// 非 7 / 8 列表头直接拒绝布局。
    #[test]
    fn unsupported_layout_errors() {
        let headers = ["model"];
        assert_eq!(
            map_columns(&headers),
            Err(IngestError::UnsupportedLayout { column_count: 1 })
        );
    }
}
