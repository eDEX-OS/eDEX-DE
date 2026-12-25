//! The session envelope (PROTOCOL.md §5.1) and every message body (§5.3–§9).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Error, Result};

/// `{"t": type, "seq": n, "ack": n, "b": body}`. `seq` 0 = unsequenced.
#[derive(Debug, Clone, PartialEq)]
pub struct Envelope {
    pub seq: u64,
    pub ack: Option<u64>,
    pub msg: Message,
}

#[derive(Serialize, Deserialize)]
struct RawEnvelope {
    t: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    seq: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ack: Option<u64>,
    #[serde(default = "empty_object")]
    b: Value,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

fn empty_object() -> Value {
    Value::Object(Default::default())
}

impl Envelope {
    pub fn new(seq: u64, ack: Option<u64>, msg: Message) -> Self {
        Self { seq, ack, msg }
    }

    /// Parse an envelope. Unknown types become [`Message::Unknown`] (to be acked and ignored).
    pub fn parse(text: &str) -> Result<Envelope> {
        let raw: RawEnvelope =
            serde_json::from_str(text).map_err(|e| Error::Json(e.to_string()))?;
        let b = if raw.b.is_null() {
            empty_object()
        } else {
            raw.b
        };
        Ok(Envelope {
            seq: raw.seq,
            ack: raw.ack,
            msg: Message::from_parts(&raw.t, b)?,
        })
    }

    /// The JSON text (field order: t, seq, ack, b).
    pub fn to_json(&self) -> String {
        let (t, b) = self.msg.to_parts();
        serde_json::to_string(&RawEnvelope {
            t,
            seq: self.seq,
            ack: self.ack,
            b,
        })
        .expect("envelope serialises")
    }

    /// A reliable message must be sequenced (§5.1).
    pub fn is_reliable(&self) -> bool {
        self.msg.is_reliable()
    }
}

macro_rules! messages {
    ($( $variant:ident($body:ty) = $name:literal, reliable = $rel:literal; )*) => {
        /// Every message of v1. Bodies are the `b` object.
        #[derive(Debug, Clone, PartialEq)]
        pub enum Message {
            $( $variant($body), )*
            /// A type this implementation doesn't know (newer peer): ack and ignore.
            Unknown { t: String, b: Value },
        }

        impl Message {
            pub fn type_name(&self) -> &str {
                match self {
                    $( Message::$variant(_) => $name, )*
                    Message::Unknown { t, .. } => t,
                }
            }

            pub fn is_reliable(&self) -> bool {
                match self {
                    $( Message::$variant(_) => $rel, )*
                    // Unknown types are reliable if the peer sent them with a seq; the envelope
                    // decides, so they count as reliable here.
                    Message::Unknown { .. } => true,
                }
            }

            pub fn from_parts(t: &str, b: Value) -> Result<Message> {
                Ok(match t {
                    $( $name => Message::$variant(
                        serde_json::from_value(b).map_err(|e| Error::Json(format!("{t}: {e}")))?
                    ), )*
                    _ => Message::Unknown { t: t.to_string(), b },
                })
            }

            pub fn to_parts(&self) -> (String, Value) {
                match self {
                    $( Message::$variant(body) => ($name.to_string(), serde_json::to_value(body).expect("body serialises")), )*
                    Message::Unknown { t, b } => (t.clone(), b.clone()),
                }
            }

            /// All type names of v1 (for docs and tests).
            pub const TYPES: &'static [&'static str] = &[$( $name, )*];
        }
    };
}

messages! {
    Hello(Hello) = "hello", reliable = false;
    SessionReset(SessionReset) = "session.reset", reliable = false;
    Ack(Empty) = "ack", reliable = false;
    Ping(Ping) = "ping", reliable = false;
    Pong(Ping) = "pong", reliable = false;
    LinkCandidates(LinkCandidates) = "link.candidates", reliable = false;
    LinkUse(LinkUse) = "link.use", reliable = false;
    LinkPolicy(LinkPolicy) = "link.policy", reliable = false;
    LinkP2pOffer(P2pOffer) = "link.p2p.offer", reliable = false;
    LinkP2pResult(OkResult) = "link.p2p.result", reliable = false;
    LinkP2pRequest(P2pRequest) = "link.p2p.request", reliable = false;
    LinkP2pClose(Empty) = "link.p2p.close", reliable = false;
    PairRequest(PairRequest) = "pair.request", reliable = false;
    PairResult(PairResult) = "pair.result", reliable = false;
    PairRevoke(Empty) = "pair.revoke", reliable = true;
    Error(ErrorBody) = "error", reliable = false;
    StatusBattery(Battery) = "status.battery", reliable = true;
    StatusDevice(DeviceStatus) = "status.device", reliable = true;
    StatusLaptop(LaptopStatus) = "status.laptop", reliable = true;
    NotifPosted(Notification) = "notif.posted", reliable = true;
    NotifRemoved(NotifKey) = "notif.removed", reliable = true;
    NotifAction(NotifAction) = "notif.action", reliable = true;
    NotifDismiss(NotifKey) = "notif.dismiss", reliable = true;
    TextThreadsGet(ThreadsGet) = "text.threads.get", reliable = true;
    TextThreads(Threads) = "text.threads", reliable = true;
    TextMessagesGet(MessagesGet) = "text.messages.get", reliable = true;
    TextMessages(Messages) = "text.messages", reliable = true;
    TextReceived(TextReceived) = "text.received", reliable = true;
    TextSend(TextSend) = "text.send", reliable = true;
    TextSendResult(TextSendResult) = "text.send.result", reliable = true;
    TextRead(ThreadRef) = "text.read", reliable = true;
    ClipSet(Clip) = "clip.set", reliable = true;
    FindRing(FindRing) = "find.ring", reliable = true;
    FindState(FindState) = "find.state", reliable = true;
    FileOffer(FileOffer) = "file.offer", reliable = true;
    FileAccept(FileAccept) = "file.accept", reliable = true;
    FileReject(FileReject) = "file.reject", reliable = true;
    FileProgress(FileProgress) = "file.progress", reliable = true;
    FileDone(FileDone) = "file.done", reliable = true;
    FileCancel(XferRef) = "file.cancel", reliable = true;
    FileGet(FileGet) = "file.get", reliable = true;
    MediaState(MediaState) = "media.state", reliable = true;
    MediaControl(MediaControl) = "media.control", reliable = true;
    CallState(CallState) = "call.state", reliable = true;
    CallSilence(Empty) = "call.silence", reliable = true;
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Empty {}

/// §5.3
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub proto: u32,
    pub min_proto: u32,
    pub device_id: String,
    pub name: String,
    /// `laptop` | `phone`
    pub kind: String,
    #[serde(default)]
    pub app: String,
    /// The link type this was sent on.
    pub link: String,
    pub session: String,
    pub last_rx: u64,
    #[serde(default)]
    pub features: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionReset {
    pub session: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ping {
    pub n: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HostPort {
    pub host: String,
    pub port: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BtCandidate {
    pub addr: String,
    pub rfcomm_uuid: String,
    #[serde(default)]
    pub psm: u16,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RelayCandidate {
    pub url: String,
}

/// §6.1
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct LinkCandidates {
    #[serde(default)]
    pub lan: Vec<HostPort>,
    #[serde(default)]
    pub tailnet: Vec<HostPort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bt: Option<BtCandidate>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<RelayCandidate>,
    /// v1.2: the laptop's address on a Wi-Fi Direct group or the phone's hotspot (§6.4).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub p2p: Vec<HostPort>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkUse {
    pub link: String,
}

/// §6.5
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinkPolicy {
    pub keepalive_s: u64,
    pub bulk_max_bt_bytes: u64,
}

/// §6.4
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct P2pOffer {
    /// `p2p` | `hotspot`
    pub mode: String,
    pub ssid: String,
    pub passphrase: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freq: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
}

/// §6.4 (v1.2): laptop asks the phone to raise a LocalOnlyHotspot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct P2pRequest {
    /// `hotspot`
    pub mode: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OkResult {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// §7.2
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PairRequest {
    pub code: String,
    pub device_id: String,
    pub name: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub os: String,
    #[serde(default)]
    pub app: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PairResult {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pair_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relay: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorBody {
    /// `proto` | `bad_frame` | `unsupported` | `internal`
    pub code: String,
    #[serde(default)]
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "ref")]
    pub ref_seq: Option<u64>,
}

/// §9.1
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Battery {
    pub level: u8,
    pub charging: bool,
    /// `ac` | `usb` | `wireless` | `none`
    #[serde(default)]
    pub plugged: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceStatus {
    /// `wifi` | `cell` | `none`
    pub network: String,
    #[serde(default)]
    pub signal: u8,
    #[serde(default)]
    pub carrier: String,
    #[serde(default)]
    pub dnd: bool,
    /// `normal` | `vibrate` | `silent`
    #[serde(default)]
    pub ringer: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LaptopStatus {
    pub battery: Option<u8>,
    pub charging: Option<bool>,
    #[serde(default)]
    pub locked: bool,
}

/// §9.2
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotifActionDef {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub input: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notification {
    pub key: String,
    pub pkg: String,
    pub app: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub text: String,
    pub time: i64,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub ongoing: bool,
    #[serde(default)]
    pub silent: bool,
    /// base64url PNG, ≤ 64×64.
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub actions: Vec<NotifActionDef>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotifKey {
    pub key: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NotifAction {
    pub key: String,
    pub action: String,
    #[serde(default)]
    pub text: Option<String>,
}

/// §9.3
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThreadsGet {
    pub before: Option<i64>,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    pub id: String,
    pub addresses: Vec<String>,
    #[serde(default)]
    pub names: Vec<String>,
    #[serde(default)]
    pub snippet: String,
    pub time: i64,
    #[serde(default)]
    pub unread: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Threads {
    pub threads: Vec<Thread>,
    #[serde(default)]
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MessagesGet {
    pub thread: String,
    pub before: Option<i64>,
    pub limit: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    pub id: String,
    pub mime: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextMessage {
    pub id: String,
    pub thread: String,
    pub from_me: bool,
    #[serde(default)]
    pub address: String,
    #[serde(default)]
    pub body: String,
    pub time: i64,
    /// `received` | `sending` | `sent` | `failed` | `read`
    pub status: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Messages {
    pub thread: String,
    pub messages: Vec<TextMessage>,
    #[serde(default)]
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextReceived {
    pub message: TextMessage,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextSend {
    pub client_id: String,
    pub addresses: Vec<String>,
    #[serde(default)]
    pub body: String,
    /// `xfer_id`s of files sent first.
    #[serde(default)]
    pub attachments: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextSendResult {
    pub client_id: String,
    pub ok: bool,
    #[serde(default)]
    pub message: Option<TextMessage>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ThreadRef {
    pub thread: String,
}

/// §9.4
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub text: String,
    pub time: i64,
}

/// §9.5
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FindRing {
    pub on: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FindState {
    pub ringing: bool,
}

/// §9.6
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileOffer {
    pub xfer_id: String,
    pub name: String,
    pub size: u64,
    #[serde(default)]
    pub mime: String,
    pub sha256: String,
    #[serde(default)]
    pub mtime: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileAccept {
    pub xfer_id: String,
    pub offset: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileReject {
    pub xfer_id: String,
    /// `declined` | `space` | `too_big`
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileProgress {
    pub xfer_id: String,
    pub received: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileDone {
    pub xfer_id: String,
    pub ok: bool,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct XferRef {
    pub xfer_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileGet {
    pub xfer_id: String,
    #[serde(rename = "ref")]
    pub reference: String,
}

/// Header of a file chunk (binary frame, §9.6).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChunkHeader {
    pub xfer_id: String,
    pub offset: u64,
}

/// §9.7
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaSession {
    pub id: String,
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    pub playing: bool,
    #[serde(default)]
    pub position_ms: i64,
    #[serde(default)]
    pub duration_ms: i64,
    #[serde(default)]
    pub can: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaState {
    pub sessions: Vec<MediaSession>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaControl {
    pub id: String,
    /// `play` | `pause` | `toggle` | `next` | `prev` | `seek`
    pub action: String,
    #[serde(default)]
    pub position_ms: Option<i64>,
}

/// §9.8
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallState {
    /// `ringing` | `offhook` | `idle`
    pub state: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub number: Option<String>,
}
