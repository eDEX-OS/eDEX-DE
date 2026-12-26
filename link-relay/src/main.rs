//! `edex-link-relay`: the eDEX Link relay. Plain WebSocket on `EDEX_RELAY_LISTEN` (default
//! 0.0.0.0:8080); TLS is terminated in front (NPM). Registrations persist in `EDEX_RELAY_STATE`
//! (default /data/registrations.json). `EDEX_RELAY_IDLE_S` (default 330) and `EDEX_RELAY_AUTH_S`
//! (default 15) set the idle reaper and the auth deadline.

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("EDEX_RELAY_LOG")
                .unwrap_or_else(|_| "info".into()),
        )
        .init();
    let addr = std::env::var("EDEX_RELAY_LISTEN")
        .unwrap_or_else(|_| "0.0.0.0:8080".into())
        .parse()?;
    let state =
        std::env::var("EDEX_RELAY_STATE").unwrap_or_else(|_| "/data/registrations.json".into());
    let mut limits = link_relay::Limits::default();
    if let Ok(r) = std::env::var("EDEX_RELAY_RATE") {
        limits.rate = r.parse()?;
    }
    // Idle reaper: ping a connection silent this long, close it 30 s later if still silent.
    if let Ok(s) = std::env::var("EDEX_RELAY_IDLE_S") {
        limits.idle = std::time::Duration::from_secs(s.parse()?);
    }
    // Deadline for a new connection to authenticate or join a rendezvous.
    if let Ok(s) = std::env::var("EDEX_RELAY_AUTH_S") {
        limits.auth = std::time::Duration::from_secs(s.parse()?);
    }
    link_relay::Server::new(Some(state.into()), limits)
        .serve(addr)
        .await
}
