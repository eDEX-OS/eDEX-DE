//! `edex-linkd`: the eDEX Link daemon (systemd user unit `edex-linkd.service`).

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_env("EDEX_LINK_LOG")
                .unwrap_or_else(|_| "info".into()),
        )
        .init();
    let mut cfg = link_daemon::Config::from_env();
    if let Ok(port) = std::env::var("EDEX_LINK_PORT") {
        if !port.trim().is_empty() {
            cfg.listen.set_port(port.trim().parse()?);
        }
    }
    if let Ok(dir) = std::env::var("EDEX_LINK_STATE") {
        cfg.state_dir = dir.into();
    }
    if let Ok(sock) = std::env::var("EDEX_LINK_SOCKET") {
        cfg.control_socket = sock.into();
    }
    // EDEX_LINK_RELAY: another relay URL, or empty to stay off the relay.
    if let Ok(r) = std::env::var("EDEX_LINK_RELAY") {
        cfg.relay = (!r.is_empty()).then_some(r);
    }
    // From eDEX-DE's Settings → eDEX Link (the unit reads `$XDG_CONFIG_HOME/edex-link/daemon.env`).
    if let Ok(v) = std::env::var("EDEX_LINK_DISABLE") {
        cfg.disabled = link_daemon::parse_disabled(&v);
    }
    if let Ok(dir) = std::env::var("EDEX_LINK_DOWNLOAD_DIR") {
        cfg.download_dir = (!dir.trim().is_empty()).then(|| dir.into());
    }
    // Interop testing only: accept pairings without the confirmation on the laptop.
    cfg.auto_confirm = std::env::var("EDEX_LINK_AUTO_CONFIRM").is_ok_and(|v| v == "1");
    link_daemon::run(cfg).await
}
