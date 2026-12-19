// SPDX-License-Identifier: MIT OR Apache-2.0
//! 封闭字符串枚举宏：历史库 DDL `CHECK` 列举值与偏好枚举值共用同一套派生逻辑。

/// 由「DDL 字符串 ↔ Rust 枚举」生成封闭字符串枚举：常量表、`as_str`/`parse`、`Display`、
/// serde（按 DDL 字符串）与 rusqlite `ToSql`/`FromSql`（未知取值即解码失败，绝不猜测）。
macro_rules! string_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $( $(#[$variant_meta:meta])* $variant:ident = $text:literal ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, ::serde::Serialize, ::serde::Deserialize)]
        pub enum $name {
            $( $(#[$variant_meta])* #[serde(rename = $text)] $variant, )+
        }

        impl $name {
            /// 全部取值（按 DDL `CHECK` 列举顺序）。
            pub const ALL: &'static [Self] = &[ $(Self::$variant),+ ];

            /// DDL 中存储的字符串。
            #[must_use]
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => $text,)+
                }
            }

            /// 由 DDL 字符串解析；未知取值返回 `None`。
            #[must_use]
            pub fn parse(text: &str) -> Option<Self> {
                match text {
                    $($text => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }

        // 宏体内的路径全部写全：`macro_rules!` 的路径在调用处解析。
        impl ::std::fmt::Display for $name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        // rusqlite 0.44：`ToSql::to_sql(&self, Assign)`（旧版的 `ToSqlOutput` 已移除）。
        impl ::rusqlite::ToSql for $name {
            fn to_sql(&self, a: ::rusqlite::types::Assign) -> ::rusqlite::Result<()> {
                a.assign_transient_text(self.as_str())
            }
        }

        impl ::rusqlite::types::FromSql for $name {
            fn column_result(
                value: ::rusqlite::types::ValueRef<'_>,
            ) -> ::rusqlite::types::FromSqlResult<Self> {
                let text = value.as_str()?;
                Self::parse(text).ok_or_else(|| {
                    ::rusqlite::types::FromSqlError::Other(Box::new(::std::io::Error::new(
                        ::std::io::ErrorKind::InvalidData,
                        concat!("unknown ", stringify!($name)),
                    )))
                })
            }
        }
    };
}

pub(crate) use string_enum;
