//! The relay against real WebSocket clients: auth, two-sided registration, forwarding within an
//! epoch, and the rejections (bad signature, unregistered pair, half registration).

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio_tungstenite::tungstenite::Message as Ws;

type Client =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn start() -> String {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(link_relay::Server::new(None, Default::default()).serve_on(l));
    format!("ws://{addr}/v1")
}

async fn text(c: &mut Client) -> Value {
    loop {
        if let Ws::Text(t) = c.next().await.unwrap().unwrap() {
            return serde_json::from_str(&t).unwrap();
        }
    }
}

async fn send(c: &mut Client, v: Value) {
    c.send(Ws::Text(v.to_string().into())).await.unwrap();
}

async fn authed(url: &str, id: &link_net::Identity) -> Client {
    let (mut c, _) = tokio_tungstenite::connect_async(url).await.unwrap();
    let ch = text(&mut c).await;
    let nonce = link_proto::unb64(ch["nonce"].as_str().unwrap()).unwrap();
    let mut msg = link_relay::AUTH_CONTEXT.to_vec();
    msg.extend_from_slice(&nonce);
    send(&mut c, json!({"t":"auth","cert": link_proto::b64(&id.cert_der),"sig": link_proto::b64(&id.sign(&msg).unwrap())})).await;
    let ok = text(&mut c).await;
    assert_eq!(ok["t"], "ok");
    assert_eq!(ok["fp"], id.fp);
    c
}

#[tokio::test]
async fn pair_forwarding_and_rejections() {
    let url = start().await;
    let laptop = link_net::Identity::generate("laptop").unwrap();
    let phone = link_net::Identity::generate("phone").unwrap();
    let pid = link_proto::pairing::pair_id(&laptop.fp, &phone.fp).unwrap();
    let mut l = authed(&url, &laptop).await;
    let mut p = authed(&url, &phone).await;

    // Half a registration is not a pair: join is refused.
    send(
        &mut l,
        json!({"t":"register","pair_id": pid,"peer_fp": phone.fp}),
    )
    .await;
    assert_eq!(text(&mut l).await["active"], false);
    send(&mut l, json!({"t":"join","pair_id": pid})).await;
    assert_eq!(text(&mut l).await["code"], "not_registered");
    // A pair_id that doesn't match the fps is refused.
    send(
        &mut p,
        json!({"t":"register","pair_id": "00".repeat(32),"peer_fp": laptop.fp}),
    )
    .await;
    assert_eq!(text(&mut p).await["code"], "pair_id");
    send(
        &mut p,
        json!({"t":"register","pair_id": pid,"peer_fp": laptop.fp}),
    )
    .await;
    assert_eq!(text(&mut p).await["active"], true);

    send(&mut l, json!({"t":"join","pair_id": pid})).await;
    let first = text(&mut l).await;
    assert_eq!(first["present"], false);
    send(&mut p, json!({"t":"join","pair_id": pid})).await;
    let pl = text(&mut l).await;
    let pp = text(&mut p).await;
    assert_eq!(
        (pl["present"].clone(), pp["present"].clone()),
        (json!(true), json!(true))
    );
    assert_eq!(pl["epoch"], pp["epoch"]);

    // Binary goes through untouched, both ways.
    p.send(Ws::Binary(vec![1u8, 2, 3].into())).await.unwrap();
    assert_eq!(
        l.next().await.unwrap().unwrap(),
        Ws::Binary(vec![1u8, 2, 3].into())
    );
    l.send(Ws::Binary(vec![9u8; 70_000].into())).await.unwrap();
    assert_eq!(
        p.next().await.unwrap().unwrap(),
        Ws::Binary(vec![9u8; 70_000].into())
    );

    // The phone leaves: the laptop hears it.
    p.close(None).await.unwrap();
    assert_eq!(text(&mut l).await["present"], false);

    // A stranger can't join the pair; a bad signature can't authenticate.
    let stranger = link_net::Identity::generate("x").unwrap();
    let mut s = authed(&url, &stranger).await;
    send(&mut s, json!({"t":"join","pair_id": pid})).await;
    assert_eq!(text(&mut s).await["code"], "not_registered");
    let (mut bad, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    let _ = text(&mut bad).await;
    send(&mut bad, json!({"t":"auth","cert": link_proto::b64(&stranger.cert_der),"sig": link_proto::b64(&stranger.sign(b"wrong").unwrap())})).await;
    assert_eq!(text(&mut bad).await["code"], "auth");
}

#[tokio::test]
async fn rendezvous_without_auth() {
    let url = start().await;
    let id = link_proto::pairing::rendezvous_id("7k3mq9xw2p");
    let (mut a, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    let (mut b, _) = tokio_tungstenite::connect_async(&url).await.unwrap();
    let _ = text(&mut a).await;
    let _ = text(&mut b).await;
    send(&mut a, json!({"t":"rendezvous","id": id})).await;
    assert_eq!(text(&mut a).await["present"], false);
    send(&mut b, json!({"t":"rendezvous","id": id})).await;
    assert_eq!(text(&mut a).await["present"], true);
    assert_eq!(text(&mut b).await["present"], true);
    a.send(Ws::Binary(b"hello"[..].to_vec().into()))
        .await
        .unwrap();
    assert_eq!(
        b.next().await.unwrap().unwrap(),
        Ws::Binary(b"hello"[..].to_vec().into())
    );
}

async fn start_with(limits: link_relay::Limits) -> String {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(link_relay::Server::new(None, limits).serve_on(l));
    format!("ws://{addr}/v1")
}

/// Both devices registered and joined; returns (laptop, phone, pair_id).
async fn joined_pair(
    url: &str,
    laptop: &link_net::Identity,
    phone: &link_net::Identity,
) -> (Client, Client, String) {
    let pid = link_proto::pairing::pair_id(&laptop.fp, &phone.fp).unwrap();
    let mut l = authed(url, laptop).await;
    let mut p = authed(url, phone).await;
    send(
        &mut l,
        json!({"t":"register","pair_id": pid,"peer_fp": phone.fp}),
    )
    .await;
    let _ = text(&mut l).await;
    send(
        &mut p,
        json!({"t":"register","pair_id": pid,"peer_fp": laptop.fp}),
    )
    .await;
    assert_eq!(text(&mut p).await["active"], true);
    send(&mut l, json!({"t":"join","pair_id": pid})).await;
    assert_eq!(text(&mut l).await["present"], false);
    send(&mut p, json!({"t":"join","pair_id": pid})).await;
    assert_eq!(text(&mut l).await["present"], true);
    assert_eq!(text(&mut p).await["present"], true);
    (l, p, pid)
}

#[tokio::test]
async fn stale_connection_ending_keeps_the_new_epoch() {
    let url = start().await;
    let laptop = link_net::Identity::generate("laptop").unwrap();
    let phone = link_net::Identity::generate("phone").unwrap();
    let (mut l, mut old, pid) = joined_pair(&url, &laptop, &phone).await;

    // The phone reconnects (new network) while the old connection still lingers.
    let mut p = authed(&url, &phone).await;
    send(&mut p, json!({"t":"join","pair_id": pid})).await;
    let e = text(&mut l).await;
    assert_eq!(e["present"], true);
    assert_eq!(text(&mut p).await["epoch"], e["epoch"]);

    // Bytes from the replaced connection go nowhere.
    old.send(Ws::Binary(vec![7u8].into())).await.unwrap();
    // The old connection finally dies: no new epoch, the live one keeps flowing.
    old.close(None).await.unwrap();
    while old.next().await.is_some() {}
    p.send(Ws::Binary(vec![1u8, 2].into())).await.unwrap();
    assert_eq!(
        l.next().await.unwrap().unwrap(),
        Ws::Binary(vec![1u8, 2].into())
    );
}

#[tokio::test]
async fn over_the_rate_limit_is_slowed_not_dropped() {
    let url = start_with(link_relay::Limits {
        rate: 200_000.0,
        burst: 50_000.0,
    })
    .await;
    let laptop = link_net::Identity::generate("laptop").unwrap();
    let phone = link_net::Identity::generate("phone").unwrap();
    let (mut l, mut p, _) = joined_pair(&url, &laptop, &phone).await;
    for i in 0..4u8 {
        p.send(Ws::Binary(vec![i; 40_000].into())).await.unwrap();
    }
    for i in 0..4u8 {
        let got = tokio::time::timeout(std::time::Duration::from_secs(5), l.next())
            .await
            .expect("a throttled message was dropped");
        assert_eq!(got.unwrap().unwrap(), Ws::Binary(vec![i; 40_000].into()));
    }
}
