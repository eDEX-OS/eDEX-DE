//! Test vectors (`vectors/*.json`, PROTOCOL.md §11). `LINK_WRITE_VECTORS=1 cargo test -p link-proto`
//! regenerates them; normally the tests check the committed files against this implementation.

use serde_json::{json, Value};

use crate::frame::Frame;
use crate::pairing::*;
use crate::*;

fn dir() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("vectors")
}

fn fp_of(label: &str) -> (String, String) {
    // Stand-in SPKI bytes; real ones are certificate SubjectPublicKeyInfo DER.
    let spki = format!("spki-der:{label}").into_bytes();
    (hex(&spki), fingerprint(&spki))
}

fn message_examples() -> Vec<Value> {
    let msg = json!({"id":"sms:123","thread":"7","from_me":false,"address":"+15551234567","body":"On my way","time":1797800000000i64,"status":"received","attachments":[{"id":"mms:45:1","mime":"image/jpeg","size":81234,"name":"IMG_0042.jpg"}]});
    vec![
        json!({"t":"hello","b":{"proto":1,"min_proto":1,"device_id":"0123456789abcdef0123456789abcdef","name":"nullsector","kind":"laptop","app":"edex-linkd 4.13.0","link":"lan","session":"9f86d081884c7d659a2feaa0c55ad015","last_rx":40,"features":["status","notif","clip","files","find","texts","media","calls"]}}),
        json!({"t":"session.reset","b":{"session":"a1b2c3d4e5f60718293a4b5c6d7e8f90"}}),
        json!({"t":"ack","b":{}}),
        json!({"t":"ping","b":{"n":7}}),
        json!({"t":"pong","b":{"n":7}}),
        json!({"t":"link.candidates","b":{"lan":[{"host":"192.168.25.77","port":47820}],"tailnet":[{"host":"100.90.62.61","port":47820},{"host":"nullsector.tail1234.ts.net","port":47820}],"bt":{"addr":"AA:BB:CC:DD:EE:FF","rfcomm_uuid":BT_RFCOMM_UUID,"psm":0},"relay":{"url":RELAY_URL}}}),
        json!({"t":"link.use","b":{"link":"bt"}}),
        json!({"t":"link.policy","b":{"keepalive_s":240,"bulk_max_bt_bytes":26214400}}),
        json!({"t":"link.p2p.offer","b":{"mode":"p2p","ssid":"DIRECT-xy-eDEX","passphrase":"k9Qm2vLr","freq":5180,"host":"192.168.49.1","port":47820}}),
        json!({"t":"link.p2p.result","b":{"ok":false,"error":"group failed"}}),
        json!({"t":"link.p2p.offer","b":{"mode":"hotspot","ssid":"AndroidShare_4821","passphrase":"x7Lp2mQe9r"}}),
        json!({"t":"link.p2p.request","b":{"mode":"hotspot"}}),
        json!({"t":"link.p2p.close","b":{}}),
        json!({"t":"link.candidates","b":{"lan":[],"tailnet":[],"p2p":[{"host":"192.168.49.1","port":47820}]}}),
        json!({"t":"pair.request","b":{"code":"7k3mq9xw2p","device_id":"fedcba9876543210fedcba9876543210","name":"Pixel 11 Pro XL","model":"Pixel 11 Pro XL","os":"Android 17","app":"edex-launcher 0.2.0"}}),
        json!({"t":"pair.result","b":{"ok":true,"device_id":"0123456789abcdef0123456789abcdef","name":"nullsector","session":"9f86d081884c7d659a2feaa0c55ad015","pair_id":"00".repeat(32),"relay":RELAY_URL}}),
        json!({"t":"pair.result","b":{"ok":false,"error":"code"}}),
        json!({"t":"pair.revoke","b":{}}),
        json!({"t":"error","b":{"code":"proto","message":"needs protocol 2","ref":12}}),
        json!({"t":"status.battery","b":{"level":64,"charging":true,"plugged":"usb"}}),
        json!({"t":"status.device","b":{"network":"cell","signal":3,"carrier":"Mint","dnd":false,"ringer":"vibrate"}}),
        json!({"t":"status.laptop","b":{"battery":null,"charging":null,"locked":false}}),
        json!({"t":"notif.posted","b":{"key":"0|com.whatsapp|1|null|10123","pkg":"com.whatsapp","app":"WhatsApp","title":"Sam","text":"Dinner at 8?","time":1797800000000i64,"group":"chat:sam","ongoing":false,"silent":false,"icon":null,"actions":[{"id":"0","title":"Reply","input":true},{"id":"1","title":"Mark as read","input":false}]}}),
        json!({"t":"notif.removed","b":{"key":"0|com.whatsapp|1|null|10123"}}),
        json!({"t":"notif.action","b":{"key":"0|com.whatsapp|1|null|10123","action":"0","text":"Sounds good"}}),
        json!({"t":"notif.dismiss","b":{"key":"0|com.whatsapp|1|null|10123"}}),
        json!({"t":"text.threads.get","b":{"before":null,"limit":50}}),
        json!({"t":"text.threads","b":{"threads":[{"id":"7","addresses":["+15551234567"],"names":["Sam"],"snippet":"On my way","time":1797800000000i64,"unread":1}],"more":true}}),
        json!({"t":"text.messages.get","b":{"thread":"7","before":1797800000000i64,"limit":100}}),
        json!({"t":"text.messages","b":{"thread":"7","messages":[msg.clone()],"more":false}}),
        json!({"t":"text.received","b":{"message":msg.clone()}}),
        json!({"t":"text.send","b":{"client_id":"c-0001","addresses":["+15551234567"],"body":"See you soon","attachments":[]}}),
        json!({"t":"text.send.result","b":{"client_id":"c-0001","ok":true,"message":msg,"error":null}}),
        json!({"t":"text.read","b":{"thread":"7"}}),
        json!({"t":"clip.set","b":{"text":"https://edex-os.github.io","time":1797800000000i64}}),
        json!({"t":"find.ring","b":{"on":true}}),
        json!({"t":"find.state","b":{"ringing":true}}),
        json!({"t":"file.offer","b":{"xfer_id":"5f0c2a9e8b7d6c5e4f3a2b1c0d9e8f7a","name":"report.pdf","size":1048576,"mime":"application/pdf","sha256":"ab".repeat(32),"mtime":1797800000000i64}}),
        json!({"t":"file.accept","b":{"xfer_id":"5f0c2a9e8b7d6c5e4f3a2b1c0d9e8f7a","offset":262144}}),
        json!({"t":"file.reject","b":{"xfer_id":"5f0c2a9e8b7d6c5e4f3a2b1c0d9e8f7a","reason":"space"}}),
        json!({"t":"file.progress","b":{"xfer_id":"5f0c2a9e8b7d6c5e4f3a2b1c0d9e8f7a","received":524288}}),
        json!({"t":"file.done","b":{"xfer_id":"5f0c2a9e8b7d6c5e4f3a2b1c0d9e8f7a","ok":false,"error":"sha256"}}),
        json!({"t":"file.cancel","b":{"xfer_id":"5f0c2a9e8b7d6c5e4f3a2b1c0d9e8f7a"}}),
        json!({"t":"file.get","b":{"xfer_id":"0a1b2c3d4e5f60718293a4b5c6d7e8f9","ref":"mms:45:1"}}),
        json!({"t":"media.state","b":{"sessions":[{"id":"spotify","app":"Spotify","title":"Song","artist":"Artist","album":"Album","playing":true,"position_ms":61000,"duration_ms":215000,"can":["play","pause","next","prev","seek"]}]}}),
        json!({"t":"media.control","b":{"id":"spotify","action":"seek","position_ms":90000}}),
        json!({"t":"call.state","b":{"state":"ringing","name":"Sam","number":null}}),
        json!({"t":"call.silence","b":{}}),
    ]
}

fn frames() -> Value {
    let envs = [
        (
            "unsequenced ping",
            Envelope::new(0, None, Message::Ping(Ping { n: 1 })),
        ),
        (
            "ack only",
            Envelope::new(0, Some(41), Message::Ack(Empty {})),
        ),
        (
            "reliable clip with piggybacked ack",
            Envelope::new(
                12,
                Some(40),
                Message::ClipSet(Clip {
                    text: "héllo ✓".into(),
                    time: 1797800000000,
                }),
            ),
        ),
        (
            "unknown type from a newer peer",
            Envelope::parse(r#"{"t":"future.thing","seq":3,"b":{"x":1}}"#).unwrap(),
        ),
    ];
    let mut out: Vec<Value> = envs
        .iter()
        .map(|(name, e)| {
            let text = e.to_json();
            json!({"name": name, "kind": "json", "json": text, "frame_hex": hex(&Frame::Json(text.clone()).encode().unwrap())})
        })
        .collect();
    let header = json!({"xfer_id":"5f0c2a9e8b7d6c5e4f3a2b1c0d9e8f7a","offset":262144});
    let data = b"\x00\x01\x02 eDEX chunk \xff".to_vec();
    out.push(
        json!({"name":"file chunk","kind":"binary","header":header,"data_hex":hex(&data),
        "frame_hex": hex(&Frame::Binary{header: header.clone(), data}.encode().unwrap())}),
    );
    Value::Array(out)
}

fn pairing() -> Value {
    let (laptop_spki, fp_l) = fp_of("laptop");
    let (phone_spki, fp_p) = fp_of("phone");
    let pid = pair_id(&fp_l, &fp_p).unwrap();
    let code = "7k3mq9xw2p";
    let uri = PairUri {
        device_id: "0123456789abcdef0123456789abcdef".into(),
        name: "nullsector (Ari's laptop)".into(),
        fp: fp_l.clone(),
        code: code.into(),
        port: PORT,
        hosts: vec![
            "192.168.25.77".into(),
            "100.90.62.61".into(),
            "nullsector.tail1234.ts.net".into(),
        ],
        bt: Some("AA:BB:CC:DD:EE:FF".into()),
        relay: Some(RELAY_URL.into()),
    };
    let ble: Vec<Value> = [0u64, 899, 900, 1797800000]
        .iter()
        .map(|t| json!({"pair_id": pid, "unix_seconds": t, "id_hex": hex(&ble_rotating_id(&pid, *t).unwrap())}))
        .collect();
    let random: [u8; 16] = core::array::from_fn(|i| (i as u8).wrapping_mul(37));
    json!({
        "fingerprints": [
            {"spki_der_hex": laptop_spki, "fp": fp_l},
            {"spki_der_hex": phone_spki, "fp": fp_p},
        ],
        "pair_id": {"fp_a": fp_l, "fp_b": fp_p, "pair_id": pid},
        "sas": {"fp_laptop": fp_l, "fp_phone": fp_p, "code": code, "sas": sas(&fp_l, &fp_p, code).unwrap()},
        "rendezvous": {"code": code, "id": rendezvous_id(code)},
        "ble": ble,
        "code_from_random": {"random_hex": hex(&random), "code": code_from_random(&random)},
        "uri": {"device_id": uri.device_id, "name": uri.name, "fp": uri.fp, "code": uri.code, "port": uri.port,
                "hosts": uri.hosts, "bt": uri.bt, "relay": uri.relay, "uri": uri.to_uri()},
    })
}

fn all() -> [(&'static str, Value); 3] {
    [
        ("frames.json", frames()),
        ("pairing.json", pairing()),
        ("messages.json", Value::Array(message_examples())),
    ]
}

#[test]
fn vectors_match_the_committed_files() {
    let write = std::env::var("LINK_WRITE_VECTORS").is_ok();
    for (name, v) in all() {
        let path = dir().join(name);
        let text = serde_json::to_string_pretty(&v).unwrap() + "\n";
        if write {
            std::fs::write(&path, &text).unwrap();
        }
        let on_disk = std::fs::read_to_string(&path).unwrap_or_default();
        assert_eq!(
            on_disk, text,
            "{name} differs from the implementation (LINK_WRITE_VECTORS=1 to regenerate)"
        );
    }
}

#[test]
fn frames_decode_back() {
    let v: Value =
        serde_json::from_str(&std::fs::read_to_string(dir().join("frames.json")).unwrap()).unwrap();
    for f in v.as_array().unwrap() {
        let bytes = unhex(f["frame_hex"].as_str().unwrap()).unwrap();
        let (frame, used) = Frame::decode(&bytes).unwrap().unwrap();
        assert_eq!(used, bytes.len());
        match frame {
            Frame::Json(t) => {
                assert_eq!(t, f["json"].as_str().unwrap());
                let e = Envelope::parse(&t).unwrap();
                assert_eq!(e.to_json(), t);
            }
            Frame::Binary { header, data } => {
                assert_eq!(header, f["header"]);
                assert_eq!(hex(&data), f["data_hex"].as_str().unwrap());
            }
        }
    }
}

#[test]
fn every_type_has_an_example_that_round_trips() {
    let v: Value =
        serde_json::from_str(&std::fs::read_to_string(dir().join("messages.json")).unwrap())
            .unwrap();
    let mut seen = std::collections::BTreeSet::new();
    for m in v.as_array().unwrap() {
        let t = m["t"].as_str().unwrap();
        let msg = Message::from_parts(t, m["b"].clone()).unwrap();
        assert!(
            !matches!(msg, Message::Unknown { .. }),
            "{t} is not a v1 type"
        );
        let (t2, b2) = msg.to_parts();
        assert_eq!(t2, t);
        assert_eq!(Message::from_parts(&t2, b2).unwrap(), msg, "{t}");
        seen.insert(t.to_string());
    }
    for t in Message::TYPES {
        assert!(seen.contains(*t), "no example for {t}");
    }
}
