// SPDX-License-Identifier: MIT OR Apache-2.0
//! `MsgType` 完整码表（规格 01 §4，`u16` 大端）与载荷上限（§2）。
//!
//! `0x0000` 非法；各分区未列出的码位为保留，收到即 `InvalidMsgType`。新增码位须走变更控制。

use core::convert::TryFrom;

use crate::error::ProtoError;
use crate::stream_header::StreamKind;

/// `Hello` / `DiscoPing` / `DiscoPong` 的载荷上限（`1024 B`）。
pub const MAX_PROBE_PAYLOAD: u32 = 1_024;
/// `RelayInvite` / `RelayJoin` / `RelayReady` 的载荷上限（`4096 B`）。
pub const MAX_RELAY_CONTROL_PAYLOAD: u32 = 4_096;
/// 其余控制帧（JSON）的载荷上限（`1 MiB`）。
pub const MAX_CONTROL_PAYLOAD: u32 = 1_048_576;
/// `DataChunk`（`48 B` 子头 + 字节体）的载荷上限（`48 + 4 MiB`）。
pub const MAX_DATA_PAYLOAD: u32 = 4_194_352;

/// 帧类型（规格 01 §4，27 个已分配码位）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u16)]
pub enum MsgType {
    /// 连接首帧：协商次版本与能力（唯一宽松解析点）。
    Hello = 0x0001,
    /// UDP 宣告 / `Probe` 流（明文未认证）。
    DiscoPing = 0x0002,
    /// UDP 单播应答 / `Probe` 流（明文未认证）。
    DiscoPong = 0x0003,
    /// 配对请求（发起方 → 对端）。
    PairReq = 0x0010,
    /// 配对应答（对端 → 发起方）。
    PairRsp = 0x0011,
    /// 打开或重开传输会话（阶段①）。
    TransferReq = 0x0101,
    /// 受理或拒绝传输会话。
    TransferRsp = 0x0102,
    /// 连接级会话打开：绑定 `conn_gen`，承载 `DEC-016` 策略开关。
    SessionOpen = 0x0103,
    /// 连接级会话接受：回显生效 `conn_gen`。
    SessionAccept = 0x0104,
    /// 单文件条目开始。
    FileOffer = 0x0105,
    /// 空目录条目（零数据块）。
    EmptyDirOffer = 0x0106,
    /// 该文件全部数据块已发出。
    FileEnd = 0x0107,
    /// 数据帧（二进制，仅 `FileData` 流）。
    DataChunk = 0x0201,
    /// 阶段③：条目已无覆盖原子发布并可见。
    FileVerifyAck = 0x0301,
    /// 全部条目阶段③完成后发出。
    TransferDone = 0x0302,
    /// 阶段④：唯一「对端已保存」终点。
    TransferDoneAck = 0x0303,
    /// 单条目失败 → 会话 `Failed`，已发布条目保留。
    FileFailed = 0x0304,
    /// 取消传输会话。
    Cancel = 0x0401,
    /// 受理后用户拒收。
    Reject = 0x0402,
    /// 会话级或连接级致命错误。
    Error = 0x0403,
    /// 聊天消息（仅 `Chat` 流）。
    ChatMsg = 0x0501,
    /// 聊天送达回执（仅 `Chat` 流）。
    ChatAck = 0x0502,
    /// 端点 ↔ 校内服协调（`Phase 1.5`）。
    Coord = 0x0601,
    /// 端点间打洞协调（`Phase 2`）。
    Dcutr = 0x0602,
    /// 中继宿主 → 受邀端点的一次性双角色票据。
    RelayInvite = 0x0603,
    /// 端点 → 中继宿主提交票据。
    RelayJoin = 0x0604,
    /// 中继宿主 → 端点：此后仅盲转发。
    RelayReady = 0x0605,
}

impl MsgType {
    /// 全部 27 个已分配码位（码位升序）。
    pub const ALL: [MsgType; 27] = [
        MsgType::Hello,
        MsgType::DiscoPing,
        MsgType::DiscoPong,
        MsgType::PairReq,
        MsgType::PairRsp,
        MsgType::TransferReq,
        MsgType::TransferRsp,
        MsgType::SessionOpen,
        MsgType::SessionAccept,
        MsgType::FileOffer,
        MsgType::EmptyDirOffer,
        MsgType::FileEnd,
        MsgType::DataChunk,
        MsgType::FileVerifyAck,
        MsgType::TransferDone,
        MsgType::TransferDoneAck,
        MsgType::FileFailed,
        MsgType::Cancel,
        MsgType::Reject,
        MsgType::Error,
        MsgType::ChatMsg,
        MsgType::ChatAck,
        MsgType::Coord,
        MsgType::Dcutr,
        MsgType::RelayInvite,
        MsgType::RelayJoin,
        MsgType::RelayReady,
    ];

    /// 线上码位。
    pub const fn to_u16(self) -> u16 {
        self as u16
    }

    /// 该帧类型的载荷上限（规格 01 §2 表）。
    pub const fn max_payload(self) -> u32 {
        match self {
            MsgType::Hello | MsgType::DiscoPing | MsgType::DiscoPong => MAX_PROBE_PAYLOAD,
            MsgType::RelayInvite | MsgType::RelayJoin | MsgType::RelayReady => {
                MAX_RELAY_CONTROL_PAYLOAD
            }
            MsgType::DataChunk => MAX_DATA_PAYLOAD,
            _ => MAX_CONTROL_PAYLOAD,
        }
    }

    /// 是否为二进制数据帧（载荷不经 JSON）。
    pub const fn is_data(self) -> bool {
        matches!(self, MsgType::DataChunk)
    }

    /// 是否为聊天帧（`ChatMsg` / `ChatAck`，`DEC-016` 帧级守卫对象）。
    pub const fn is_chat(self) -> bool {
        matches!(self, MsgType::ChatMsg | MsgType::ChatAck)
    }

    /// 是否为传输会话级控制帧（消息体携带 `session_id` + `transfer_generation`）。
    pub const fn is_transfer_frame(self) -> bool {
        matches!(
            self,
            MsgType::TransferReq
                | MsgType::TransferRsp
                | MsgType::FileOffer
                | MsgType::EmptyDirOffer
                | MsgType::FileEnd
                | MsgType::FileVerifyAck
                | MsgType::TransferDone
                | MsgType::TransferDoneAck
                | MsgType::FileFailed
                | MsgType::Cancel
                | MsgType::Reject
        )
    }

    /// R4：该帧类型是否允许出现在给定流类型的流上。
    pub const fn allowed_on_stream(self, kind: StreamKind) -> bool {
        match kind {
            StreamKind::Control => !matches!(
                self,
                MsgType::DataChunk
                    | MsgType::ChatMsg
                    | MsgType::ChatAck
                    | MsgType::DiscoPing
                    | MsgType::DiscoPong
            ),
            StreamKind::FileData => matches!(self, MsgType::DataChunk),
            StreamKind::Chat => matches!(self, MsgType::ChatMsg | MsgType::ChatAck),
            StreamKind::Probe => matches!(self, MsgType::DiscoPing | MsgType::DiscoPong),
        }
    }

    /// 静态名称（与码表一致）。
    pub const fn as_str(self) -> &'static str {
        match self {
            MsgType::Hello => "Hello",
            MsgType::DiscoPing => "DiscoPing",
            MsgType::DiscoPong => "DiscoPong",
            MsgType::PairReq => "PairReq",
            MsgType::PairRsp => "PairRsp",
            MsgType::TransferReq => "TransferReq",
            MsgType::TransferRsp => "TransferRsp",
            MsgType::SessionOpen => "SessionOpen",
            MsgType::SessionAccept => "SessionAccept",
            MsgType::FileOffer => "FileOffer",
            MsgType::EmptyDirOffer => "EmptyDirOffer",
            MsgType::FileEnd => "FileEnd",
            MsgType::DataChunk => "DataChunk",
            MsgType::FileVerifyAck => "FileVerifyAck",
            MsgType::TransferDone => "TransferDone",
            MsgType::TransferDoneAck => "TransferDoneAck",
            MsgType::FileFailed => "FileFailed",
            MsgType::Cancel => "Cancel",
            MsgType::Reject => "Reject",
            MsgType::Error => "Error",
            MsgType::ChatMsg => "ChatMsg",
            MsgType::ChatAck => "ChatAck",
            MsgType::Coord => "Coord",
            MsgType::Dcutr => "Dcutr",
            MsgType::RelayInvite => "RelayInvite",
            MsgType::RelayJoin => "RelayJoin",
            MsgType::RelayReady => "RelayReady",
        }
    }
}

impl core::fmt::Display for MsgType {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl TryFrom<u16> for MsgType {
    type Error = ProtoError;

    /// 已分配码位 → 变体；`0x0000` 与保留码位 → `InvalidMsgType`。
    fn try_from(raw: u16) -> Result<Self, <Self as TryFrom<u16>>::Error> {
        match raw {
            0x0001 => Ok(MsgType::Hello),
            0x0002 => Ok(MsgType::DiscoPing),
            0x0003 => Ok(MsgType::DiscoPong),
            0x0010 => Ok(MsgType::PairReq),
            0x0011 => Ok(MsgType::PairRsp),
            0x0101 => Ok(MsgType::TransferReq),
            0x0102 => Ok(MsgType::TransferRsp),
            0x0103 => Ok(MsgType::SessionOpen),
            0x0104 => Ok(MsgType::SessionAccept),
            0x0105 => Ok(MsgType::FileOffer),
            0x0106 => Ok(MsgType::EmptyDirOffer),
            0x0107 => Ok(MsgType::FileEnd),
            0x0201 => Ok(MsgType::DataChunk),
            0x0301 => Ok(MsgType::FileVerifyAck),
            0x0302 => Ok(MsgType::TransferDone),
            0x0303 => Ok(MsgType::TransferDoneAck),
            0x0304 => Ok(MsgType::FileFailed),
            0x0401 => Ok(MsgType::Cancel),
            0x0402 => Ok(MsgType::Reject),
            0x0403 => Ok(MsgType::Error),
            0x0501 => Ok(MsgType::ChatMsg),
            0x0502 => Ok(MsgType::ChatAck),
            0x0601 => Ok(MsgType::Coord),
            0x0602 => Ok(MsgType::Dcutr),
            0x0603 => Ok(MsgType::RelayInvite),
            0x0604 => Ok(MsgType::RelayJoin),
            0x0605 => Ok(MsgType::RelayReady),
            other => Err(ProtoError::InvalidMsgType { raw: other }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_table_is_exhaustive_and_bijective() {
        let mut seen = std::collections::HashSet::new();
        for t in MsgType::ALL {
            assert!(seen.insert(t.to_u16()));
            assert_eq!(MsgType::try_from(t.to_u16()), Ok(t));
        }
        assert_eq!(seen.len(), 27);
        for raw in 0u16..=u16::MAX {
            match MsgType::try_from(raw) {
                Ok(t) => assert!(seen.contains(&t.to_u16())),
                Err(e) => assert_eq!(e.code(), crate::error_code::ErrorCode::InvalidMsgType),
            }
        }
    }

    #[test]
    fn payload_limits() {
        assert_eq!(MsgType::Hello.max_payload(), MAX_PROBE_PAYLOAD);
        assert_eq!(MsgType::RelayReady.max_payload(), MAX_RELAY_CONTROL_PAYLOAD);
        assert_eq!(MsgType::TransferReq.max_payload(), MAX_CONTROL_PAYLOAD);
        assert_eq!(MsgType::DataChunk.max_payload(), MAX_DATA_PAYLOAD);
    }

    #[test]
    fn r4_whitelist_matrix() {
        use StreamKind::{Chat, Control, FileData, Probe};
        for t in MsgType::ALL {
            let places = [
                t.allowed_on_stream(Control),
                t.allowed_on_stream(FileData),
                t.allowed_on_stream(Chat),
                t.allowed_on_stream(Probe),
            ];
            assert_eq!(
                places.iter().filter(|p| **p).count(),
                1,
                "{t} must map to exactly one stream kind"
            );
        }
        assert!(MsgType::Hello.allowed_on_stream(Control));
        assert!(MsgType::DataChunk.allowed_on_stream(FileData));
        assert!(MsgType::ChatMsg.allowed_on_stream(Chat));
        assert!(MsgType::DiscoPing.allowed_on_stream(Probe));
    }
}
