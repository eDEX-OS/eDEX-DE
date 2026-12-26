use super::*;
use ui::form::ControlKind;

fn ctx() -> Ctx {
    Ctx {
        paired: true,
        site: "https://aetheris.example.com".into(),
    }
}

fn sample_admin() -> Value {
    json!({
        "groups": [
            {"id": "andrew", "name": "Andrew", "rules": "Be nice.", "default_agent": null, "parent_id": null,
             "agents": ["site"], "members": [{"id": 2, "name": "Andrew", "status": "active"}],
             "permissions": {"default": {"push": "deny"}, "guest:2": {"edit": "allow"}},
             "sync": {"ok": true, "at": 1700000000.0}},
            {"id": "family", "name": "Family", "rules": "", "default_agent": null, "parent_id": "andrew",
             "agents": [], "members": [], "permissions": {}, "sync": null}
        ],
        "guests": [
            {"id": 2, "name": "Andrew", "email": null, "status": "active", "last_seen": null, "has_password": false,
             "passkeys": 1, "groups": ["andrew"], "invite": {"expires_at": 1700000000.0},
             "tokens": [
                 {"id": 9, "name": "Andrew's Claude", "status": "active", "groups": ["andrew"], "last_used": null, "expires_at": null},
                 {"id": 10, "name": "Old", "status": "revoked", "groups": [], "last_used": null, "expires_at": null}
             ]},
            {"id": 5, "name": "Gone", "email": "g@example.com", "status": "revoked", "last_seen": null, "has_password": true,
             "passkeys": 0, "groups": [], "invite": null, "tokens": []}
        ],
        "projects": [
            {"project": "site", "title": "The website", "archived": false},
            {"project": "game", "title": "Game", "archived": false},
            {"project": "old", "title": "Old", "archived": true}
        ],
        "actions": ["answer", "edit", "push", "deploy", "outward", "spend", "new_work"],
        "builtin": {"answer": "allow", "edit": "ask", "push": "ask", "deploy": "ask", "outward": "deny", "spend": "deny", "new_work": "ask"},
        "clashes": []
    })
}

fn sample_devices() -> Value {
    json!({"devices": [
        {"id": 3, "name": "nullsector", "kind": "desktop", "scopes": ["chat", "status", "exec"], "caps": ["notify"],
         "created_at": 1700000000.0, "last_seen": 1700000100.0, "expires_at": null, "online": true},
        {"id": 4, "name": "Pixel", "kind": "android", "scopes": ["chat"], "caps": [], "created_at": 1700000000.0}
    ]})
}

fn model() -> Model {
    Model {
        settings: Load::Ready(
            json!({"voiceReplies": true, "dictation": false, "showThinking": true,
            "notifyQuestions": true, "notifyMessages": false, "notifyMilestones": true}),
        ),
        devices: Load::Ready(sample_devices()),
        admin: Load::Ready(sample_admin()),
        instance: Load::Ready(
            json!({"url": "https://aetheris.example.com", "owner": "Ari", "version": "v0.5.31",
            "backend": {"version": "0.4.147", "tts": true, "provider": "kokoro", "discord": true},
            "passkeys": [{"id": "k1", "name": "Laptop", "created_at": 1700000000.0, "last_used": null}],
            "totp": true, "recoveryLeft": 7}),
        ),
        audit: Load::Ready(json!({"rows": [
            {"ts": 1700000000.0, "source": "web", "action": "guest.created", "actor": "owner", "group": null, "detail": "Andrew → andrew", "ip": "1.2.3.4"},
            {"ts": 1699999000.0, "source": "backend", "action": "push", "actor": "guest:2", "group": "andrew", "detail": "", "ip": null}
        ]})),
        ..Default::default()
    }
}

fn action_of(acts: &[(u32, Action)], id: u32) -> Option<&Action> {
    acts.iter().find(|(i, _)| *i == id).map(|(_, a)| a)
}

fn body(p: Option<Pending>) -> Value {
    match p.expect("a request").req {
        Req::Settings(v) | Req::Devices(v) | Req::Groups(v) | Req::Guests(v) => v,
    }
}

#[test]
fn every_tab_builds_with_unique_small_ids() {
    let m = model();
    for tab in 0..TAB_DESKTOP {
        let (form, acts) = build(&m, &ctx(), tab);
        assert!(!form.sections.is_empty(), "tab {tab} is empty");
        let mut seen = std::collections::HashSet::new();
        for c in form.controls().filter(|c| c.id != 0) {
            assert!(c.id < 1 << 16, "id {} too large", c.id);
            assert!(
                !(3000..3100).contains(&c.id),
                "id {} is the desktop tab's",
                c.id
            );
            assert!(seen.insert(c.id), "tab {tab}: id {} twice", c.id);
        }
        // Every interactive control has an action, and every action a control.
        for c in form.controls().filter(|c| c.is_focusable()) {
            assert!(
                action_of(&acts, c.id).is_some(),
                "tab {tab}: {} has no action",
                c.label
            );
        }
        for (id, _) in &acts {
            assert!(form.control(*id).is_some());
        }
    }
}

#[test]
fn app_tab_reads_the_settings() {
    let (form, acts) = build(&model(), &ctx(), TAB_APP);
    let c = form.control(ids::APP).unwrap();
    assert!(c.label.starts_with("Voice replies"));
    assert!(c.label.contains("kokoro"));
    assert_eq!(c.kind, ControlKind::Toggle(true));
    assert_eq!(
        form.control(ids::APP + 1).unwrap().kind,
        ControlKind::Toggle(false)
    );
    assert_eq!(
        action_of(&acts, ids::APP + 5),
        Some(&Action::SetSetting("notifyMilestones"))
    );
    assert_eq!(
        body(request(
            &model(),
            &Action::SetSetting("dictation"),
            &Change::Toggle(true)
        )),
        json!({"dictation": true})
    );
}

#[test]
fn owner_tabs_ask_for_the_grant() {
    let mut m = model();
    m.admin = Load::Grant;
    m.devices = Load::Grant;
    m.me = Some((3, "nullsector".into()));
    for tab in [TAB_DEVICES, TAB_GUESTS, TAB_PERMS] {
        let (form, acts) = build(&m, &ctx(), tab);
        let notes: Vec<&str> = form
            .controls()
            .filter_map(|c| match &c.kind {
                ControlKind::Note(t) => Some(t.as_str()),
                _ => None,
            })
            .collect();
        assert!(
            notes.iter().any(|t| t.contains(
                "Grant “Owner settings” to this desktop on the website (Settings → Devices → nullsector → Owner settings), then reopen this tab."
            )),
            "tab {tab}: {notes:?}"
        );
        assert_eq!(action_of(&acts, ids::OPEN_WEB), Some(&Action::OpenWebsite));
    }
    // The app tab doesn't need it.
    let (form, _) = build(&m, &ctx(), TAB_APP);
    assert!(form.control(ids::APP).is_some());
    // Loading, and not paired.
    m.admin = Load::Loading;
    let (form, _) = build(&m, &ctx(), TAB_GUESTS);
    assert!(form
        .controls()
        .any(|c| c.kind == ControlKind::Note("Loading…".into())));
    let (form, _) = build(
        &m,
        &Ctx {
            paired: false,
            site: String::new(),
        },
        TAB_GUESTS,
    );
    assert!(form.controls().any(
        |c| matches!(&c.kind, ControlKind::Note(t) if t.starts_with("Pair this desktop first"))
    ));
}

#[test]
fn devices_tab_lists_and_maps_ids() {
    let mut m = model();
    m.me = Some((3, "nullsector".into()));
    let (form, acts) = build(&m, &ctx(), TAB_DEVICES);
    assert!(form
        .sections
        .iter()
        .any(|s| s.title == "● nullsector · Desktop · online · this desktop"));
    assert!(form.sections.iter().any(|s| s.title == "○ Pixel · Phone"));
    assert_eq!(
        action_of(&acts, ids::device(0, 0)),
        Some(&Action::Unpair(3))
    );
    assert_eq!(
        action_of(&acts, ids::device(0, 1)),
        Some(&Action::Grant(3, "exec"))
    );
    assert_eq!(
        action_of(&acts, ids::device(0, 4)),
        Some(&Action::Grant(3, "admin"))
    );
    assert_eq!(
        action_of(&acts, ids::device(1, 1)),
        Some(&Action::Grant(4, "phone"))
    );
    assert_eq!(
        form.control(ids::device(0, 1)).unwrap().kind,
        ControlKind::Toggle(true)
    );
    assert_eq!(
        form.control(ids::device(0, 2)).unwrap().kind,
        ControlKind::Toggle(false)
    );
    assert_eq!(
        form.control(ids::device(0, 0)).unwrap().kind,
        ControlKind::Button("UNPAIR".into())
    );
    // The first click on UNPAIR asks.
    m.confirm = Some(Action::Unpair(3));
    let (form, _) = build(&m, &ctx(), TAB_DEVICES);
    assert_eq!(
        form.control(ids::device(0, 0)).unwrap().kind,
        ControlKind::Button("CONFIRM UNPAIR".into())
    );
    assert!(confirm_text(&m, &Action::Unpair(3)).starts_with("Unpair nullsector?"));
}

#[test]
fn device_bodies_match_the_website() {
    let mut m = model();
    m.pair_kind = 1;
    m.pair_ttl = 1;
    assert_eq!(
        body(request(&m, &Action::Pair, &Change::Button)),
        json!({"action": "pair", "name": "Desktop", "kind": "desktop", "ttlDays": 30})
    );
    m.pair_kind = 0;
    m.pair_ttl = 0;
    assert_eq!(
        body(request(&m, &Action::Pair, &Change::Button)),
        json!({"action": "pair", "name": "Phone", "kind": "android", "ttlDays": null})
    );
    assert_eq!(
        body(request(&m, &Action::Unpair(3), &Change::Button)),
        json!({"action": "revoke", "id": 3})
    );
    assert_eq!(
        body(request(
            &m,
            &Action::Grant(3, "exec"),
            &Change::Toggle(false)
        )),
        json!({"action": "scopes", "id": 3, "scopes": ["chat", "status"]})
    );
    assert_eq!(
        body(request(
            &m,
            &Action::Grant(3, "context"),
            &Change::Toggle(true)
        )),
        json!({"action": "scopes", "id": 3, "scopes": ["chat", "status", "exec", "context"]})
    );
    assert!(request(&m, &Action::Grant(99, "exec"), &Change::Toggle(true)).is_none());
}

#[test]
fn pairing_code_shows_spaced_with_copy_buttons() {
    let mut m = model();
    m.pair = Some(PairShown {
        code: "ABCDEFGH".into(),
        link: "aetheris://pair?server=x&code=ABCDEFGH".into(),
        desktop: true,
        at: Instant::now(),
    });
    let (form, acts) = build(&m, &ctx(), TAB_DEVICES);
    assert!(form
        .controls()
        .any(|c| c.kind == ControlKind::Info("ABCD EFGH".into())
            && c.label == "Pairing code · desktop"));
    assert_eq!(
        action_of(&acts, ids::COPY_CODE),
        Some(&Action::CopyPairCode)
    );
    assert_eq!(
        action_of(&acts, ids::COPY_LINK),
        Some(&Action::CopyPairLink)
    );
    assert_eq!(
        form.control(ids::PAIR).unwrap().kind,
        ControlKind::Button("NEW CODE".into())
    );
    assert_eq!(spaced_code("ABCD"), "ABCD");
}

#[test]
fn guests_tab_maps_ids() {
    let m = model();
    let (form, acts) = build(&m, &ctx(), TAB_GUESTS);
    let g = |slot| action_of(&acts, ids::group(0, slot)).cloned();
    assert_eq!(g(0), Some(Action::GroupName("andrew".into())));
    assert_eq!(g(2), Some(Action::GroupAgents("andrew".into())));
    assert_eq!(g(5), Some(Action::GroupParent("andrew".into())));
    assert_eq!(g(10), Some(Action::GroupDelete("andrew".into())));
    assert_eq!(
        action_of(&acts, ids::group(1, 5)),
        Some(&Action::GroupParent("family".into()))
    );
    assert_eq!(
        action_of(&acts, ids::guest(0, 5)),
        Some(&Action::GuestTokens(2))
    );
    assert_eq!(
        action_of(&acts, ids::guest(0, 9)),
        Some(&Action::TokenCreate(2))
    );
    // Agent choices: live projects plus the group's own; archived ones left out.
    match &form.control(ids::group(0, 2)).unwrap().kind {
        ControlKind::List { items, .. } => {
            let labels: Vec<_> = items
                .iter()
                .map(|i| (i.label.as_str(), i.action.as_deref()))
                .collect();
            assert_eq!(
                labels,
                vec![("The website", Some("REMOVE")), ("Game", Some("ADD"))]
            );
        }
        k => panic!("{k:?}"),
    }
    // "Family" sits inside "Andrew".
    match &form.control(ids::group(1, 5)).unwrap().kind {
        ControlKind::Choice { options, selected } => {
            assert_eq!(
                options,
                &vec!["None (top level)".to_string(), "Andrew".into()]
            );
            assert_eq!(*selected, 1);
        }
        k => panic!("{k:?}"),
    }
    // Revoked tokens have no button; a revoked guest has no token form or revoke button.
    match &form.control(ids::guest(0, 5)).unwrap().kind {
        ControlKind::List { items, .. } => {
            assert_eq!(items[0].action.as_deref(), Some("REVOKE"));
            assert_eq!(items[1].action, None);
        }
        k => panic!("{k:?}"),
    }
    assert!(form.control(ids::guest(1, 4)).is_none());
    assert!(form.control(ids::guest(1, 9)).is_none());
}

#[test]
fn group_bodies_match_the_website() {
    let mut m = model();
    assert_eq!(
        body(request(
            &m,
            &Action::GroupAgents("andrew".into()),
            &Change::ListAction(1)
        )),
        json!({"action": "agents", "gid": "andrew", "projects": ["site", "game"]})
    );
    assert_eq!(
        body(request(
            &m,
            &Action::GroupAgents("andrew".into()),
            &Change::ListAction(0)
        )),
        json!({"action": "agents", "gid": "andrew", "projects": []})
    );
    m.drafts
        .insert(Action::GroupAgentKey("andrew".into()), " later ".into());
    let p = request(&m, &Action::GroupAddAgent("andrew".into()), &Change::Button).unwrap();
    assert_eq!(p.clear, vec![Action::GroupAgentKey("andrew".into())]);
    assert_eq!(
        body(Some(p)),
        json!({"action": "agents", "gid": "andrew", "projects": ["site", "later"]})
    );
    // Rename needs a changed, non-empty name.
    assert!(request(&m, &Action::GroupRename("andrew".into()), &Change::Button).is_none());
    m.drafts
        .insert(Action::GroupName("andrew".into()), "Andy".into());
    assert_eq!(
        body(request(
            &m,
            &Action::GroupRename("andrew".into()),
            &Change::Button
        )),
        json!({"action": "rename", "gid": "andrew", "name": "Andy"})
    );
    assert!(request(&m, &Action::CreateGroup, &Change::Button).is_none());
    m.drafts.insert(Action::NewGroupName, "Work".into());
    assert_eq!(
        body(request(&m, &Action::CreateGroup, &Change::Button)),
        json!({"action": "create", "name": "Work"})
    );
    assert_eq!(
        body(request(
            &m,
            &Action::GroupParent("family".into()),
            &Change::Choice(0)
        )),
        json!({"action": "parent", "gid": "family", "parent": null})
    );
    assert_eq!(
        body(request(
            &m,
            &Action::GroupParent("family".into()),
            &Change::Choice(1)
        )),
        json!({"action": "parent", "gid": "family", "parent": "andrew"})
    );
    assert_eq!(
        body(request(
            &m,
            &Action::GroupDefault("andrew".into()),
            &Change::Choice(1)
        )),
        json!({"action": "default", "gid": "andrew", "project": "site"})
    );
    assert_eq!(
        body(request(
            &m,
            &Action::GroupDefault("andrew".into()),
            &Change::Choice(0)
        )),
        json!({"action": "default", "gid": "andrew", "project": null})
    );
    assert_eq!(
        body(request(
            &m,
            &Action::GroupSaveRules("andrew".into()),
            &Change::Button
        )),
        json!({"action": "rules", "gid": "andrew", "rules": "Be nice."})
    );
    assert_eq!(
        body(request(
            &m,
            &Action::GroupSync("andrew".into()),
            &Change::Button
        )),
        json!({"action": "sync", "gid": "andrew"})
    );
    assert_eq!(
        body(request(
            &m,
            &Action::GroupDelete("andrew".into()),
            &Change::Button
        )),
        json!({"action": "delete", "gid": "andrew"})
    );
}

#[test]
fn guest_bodies_match_the_website() {
    let mut m = model();
    m.drafts.insert(Action::NewGuestName, "Bea".into());
    m.picks
        .insert(Action::NewGuestGroups, vec!["family".into()]);
    let p = request(&m, &Action::CreateGuest, &Change::Button).unwrap();
    assert!(p
        .secret_title
        .as_deref()
        .unwrap()
        .starts_with("Invite link for Bea"));
    assert_eq!(
        body(Some(p)),
        json!({"action": "create", "name": "Bea", "groups": ["family"]})
    );
    m.drafts
        .insert(Action::NewGuestEmail, "bea@example.com".into());
    assert_eq!(
        body(request(&m, &Action::CreateGuest, &Change::Button)),
        json!({"action": "create", "name": "Bea", "email": "bea@example.com", "groups": ["family"]})
    );
    assert_eq!(
        body(request(&m, &Action::GuestGroups(2), &Change::ListAction(1))),
        json!({"action": "groups", "id": 2, "groups": ["andrew", "family"]})
    );
    for (a, name) in [
        (Action::GuestInvite(2), "invite"),
        (Action::GuestRevokeInvite(2), "revoke-invite"),
        (Action::GuestSuspend(2), "suspend"),
        (Action::GuestReactivate(2), "reactivate"),
        (Action::GuestRevoke(2), "revoke"),
    ] {
        assert_eq!(
            body(request(&m, &a, &Change::Button)),
            json!({"action": name, "id": 2})
        );
    }
    // A token row's button revokes that token (the revoked row does nothing).
    let a = resolve(&m, Action::GuestTokens(2), &Change::ListAction(0));
    assert_eq!(a, Action::TokenRevoke(9));
    assert!(a.destructive());
    assert_eq!(
        body(request(&m, &a, &Change::ListAction(0))),
        json!({"action": "token-revoke", "token": 9})
    );
    let b = resolve(&m, Action::GuestTokens(2), &Change::ListAction(1));
    assert!(request(&m, &b, &Change::ListAction(1)).is_none());
    // A new token: the default name and the guest's groups, then typed ones.
    assert_eq!(
        body(request(&m, &Action::TokenCreate(2), &Change::Button)),
        json!({"action": "token-create", "id": 2, "name": "Andrew's Claude", "groups": ["andrew"], "ttlDays": null})
    );
    m.drafts.insert(Action::TokenName(2), "Bot".into());
    m.drafts.insert(Action::TokenTtl(2), "30".into());
    let p = request(&m, &Action::TokenCreate(2), &Change::Button).unwrap();
    assert!(p.secret_title.as_deref().unwrap().contains("\"Bot\""));
    assert_eq!(
        body(Some(p)),
        json!({"action": "token-create", "id": 2, "name": "Bot", "groups": ["andrew"], "ttlDays": 30})
    );
    m.picks.insert(Action::TokenGroups(2), vec![]);
    assert!(request(&m, &Action::TokenCreate(2), &Change::Button).is_none());
}

#[test]
fn permissions_matrix_and_bodies() {
    let m = model();
    let (form, acts) = build(&m, &ctx(), TAB_PERMS);
    assert!(form
        .sections
        .iter()
        .any(|s| s.title == "Andrew · Group default"));
    assert!(form.sections.iter().any(|s| s.title == "Andrew · Andrew"));
    assert!(form
        .sections
        .iter()
        .any(|s| s.title == "Family · Group default"));
    // push (action 2) for the group default: deny; for guest:2 it inherits the default's deny.
    match &form.control(ids::perm(0, 0, 2)).unwrap().kind {
        ControlKind::Choice { options, selected } => {
            assert_eq!(options[0], "inherit (ask)");
            assert_eq!(*selected, 3);
        }
        k => panic!("{k:?}"),
    }
    match &form.control(ids::perm(0, 1, 2)).unwrap().kind {
        ControlKind::Choice { options, selected } => {
            assert_eq!(options[0], "inherit (deny)");
            assert_eq!(*selected, 0);
        }
        k => panic!("{k:?}"),
    }
    let a = action_of(&acts, ids::perm(0, 1, 2)).unwrap().clone();
    assert_eq!(
        a,
        Action::Permission {
            gid: "andrew".into(),
            subject: "guest:2".into(),
            perm: "push".into()
        }
    );
    assert_eq!(
        body(request(&m, &a, &Change::Choice(2))),
        json!({"action": "permission", "gid": "andrew", "subject": "guest:2", "perm": "push", "mode": "ask"})
    );
    assert_eq!(
        body(request(&m, &a, &Change::Choice(0))),
        json!({"action": "permission", "gid": "andrew", "subject": "guest:2", "perm": "push", "mode": null})
    );
}

#[test]
fn audit_signin_and_instance_tabs() {
    let mut m = model();
    m.audit_more = true;
    let (form, acts) = build(&m, &ctx(), TAB_AUDIT);
    match &form.control(ids::AUDIT_ROWS).unwrap().kind {
        ControlKind::List { items, .. } => {
            assert_eq!(items.len(), 2);
            assert!(items[0].label.ends_with("guest.created"));
            assert_eq!(items[0].detail, "owner · Andrew → andrew · 1.2.3.4");
            assert!(items[1].label.ends_with("push ·b"));
            assert_eq!(items[1].detail, "Andrew · Andrew");
        }
        k => panic!("{k:?}"),
    }
    assert_eq!(
        action_of(&acts, ids::AUDIT_OLDER),
        Some(&Action::AuditOlder)
    );
    match &form.control(ids::AUDIT_GUEST).unwrap().kind {
        ControlKind::Choice { options, .. } => assert_eq!(options.len(), 3),
        k => panic!("{k:?}"),
    }

    let (form, acts) = build(&m, &ctx(), TAB_SIGNIN);
    assert!(form.controls().any(|c| c.label == "Laptop"));
    assert!(form
        .controls()
        .any(|c| c.label == "Recovery codes left" && c.kind == ControlKind::Info("7".into())));
    assert_eq!(action_of(&acts, ids::OPEN_WEB), Some(&Action::OpenWebsite));

    let (form, _) = build(&m, &ctx(), TAB_INSTANCE);
    let info = |l: &str| {
        form.controls()
            .find(|c| c.label == l)
            .map(|c| c.kind.clone())
            .unwrap()
    };
    assert_eq!(info("Owner"), ControlKind::Info("Ari".into()));
    assert_eq!(info("Backend"), ControlKind::Info("0.4.147".into()));
    assert_eq!(info("Discord"), ControlKind::Info("on (optional)".into()));
    assert!(form
        .controls()
        .any(|c| matches!(&c.kind, ControlKind::Note(t) if t.contains("AGPL-3.0-or-later"))));
    // Without the grant the address still shows.
    m.instance = Load::Grant;
    let (form, _) = build(&m, &ctx(), TAB_INSTANCE);
    assert!(form.controls().any(|c| c.label == "Address"
        && c.kind == ControlKind::Info("https://aetheris.example.com".into())));
}

#[test]
fn secrets_show_once_and_never_in_debug() {
    let mut m = model();
    m.secret = Some(Secret {
        tab: TAB_GUESTS,
        title: "Invite link for Bea".into(),
        value: "https://x/invite/SECRET123".into(),
    });
    let (form, acts) = build(&m, &ctx(), TAB_GUESTS);
    assert_eq!(form.sections[0].title, "Shown only now");
    assert!(form
        .controls()
        .any(|c| matches!(&c.kind, ControlKind::Note(t) if t.contains("SECRET123"))));
    assert_eq!(
        action_of(&acts, ids::COPY_SECRET),
        Some(&Action::CopySecret)
    );
    // Only on the tab that made it.
    let (form, _) = build(&m, &ctx(), TAB_PERMS);
    assert!(!form
        .controls()
        .any(|c| matches!(&c.kind, ControlKind::Note(t) if t.contains("SECRET123"))));
    let r = AdminResult::Done(
        request(&m, &Action::GuestInvite(2), &Change::Button).unwrap(),
        Ok(json!({"invite": {"url": "https://x/invite/SECRET123"}})),
    );
    assert!(!format!("{r:?}").contains("SECRET123"));
}

#[test]
fn failures_read_grant_and_reauth() {
    let f = Fail::from(
        &aetheris_client::Error::Forbidden {
            scope: Some("admin".into()),
        },
        true,
    );
    assert!(f.grant && !f.reauth);
    let f = Fail::from(
        &aetheris_client::Error::Http(403, "Confirm with your passkey to grant that.".into()),
        true,
    );
    assert!(!f.grant && f.reauth);
    assert_eq!(f.msg, "Confirm with your passkey to grant that.");
    // /api/settings: a 401 is not about the grant.
    let f = Fail::from(&aetheris_client::Error::Unauthorized, false);
    assert!(!f.grant);
}

fn audit_rows(ts: &[f64]) -> Value {
    json!({ "rows": ts.iter().map(|t| json!({"ts": t, "action": "x"})).collect::<Vec<_>>() })
}

fn audit_ts(m: &Model) -> Vec<f64> {
    m.audit
        .ready()
        .and_then(|v| v.get("rows"))
        .and_then(Value::as_array)
        .map(|r| r.iter().filter_map(|x| x["ts"].as_f64()).collect())
        .unwrap_or_default()
}

#[test]
fn an_older_audit_page_for_a_replaced_load_is_dropped() {
    let mut m = Model {
        audit_gen: 1,
        ..Default::default()
    };
    m.audit_result(1, false, Ok(audit_rows(&[30.0, 20.0])));
    assert_eq!(audit_ts(&m), vec![30.0, 20.0]);
    // "Older" was asked for under load 1, then the filter changed (load 2) and its answer came
    // first: the late older page of the old filter must not land under the new rows.
    m.audit_gen = 2;
    m.audit_result(2, false, Ok(audit_rows(&[25.0])));
    m.audit_result(1, true, Ok(audit_rows(&[10.0, 5.0])));
    assert_eq!(audit_ts(&m), vec![25.0]);
    // The current load's older page appends once and frees the button.
    m.audit_older_busy = true;
    m.audit_result(2, true, Ok(audit_rows(&[15.0])));
    assert_eq!(audit_ts(&m), vec![25.0, 15.0]);
    assert!(!m.audit_older_busy && !m.audit_more);
    // An older page arriving while a fresh load is still loading is dropped too.
    m.audit = Load::Loading;
    m.audit_result(2, true, Ok(audit_rows(&[1.0])));
    assert_eq!(m.audit, Load::Loading);
}

#[test]
fn taking_owner_settings_from_this_desktop_asks_first() {
    let mut m = model();
    m.me = Some((3, "nullsector".into()));
    let off = Change::Toggle(false);
    assert!(m.needs_confirm(&Action::Grant(3, "admin"), &off));
    assert!(confirm_text(&m, &Action::Grant(3, "admin")).contains("passkey"));
    // Other scopes, other devices and switching it on go straight through.
    assert!(!m.needs_confirm(&Action::Grant(3, "exec"), &off));
    assert!(!m.needs_confirm(&Action::Grant(4, "admin"), &off));
    assert!(!m.needs_confirm(&Action::Grant(3, "admin"), &Change::Toggle(true)));
    assert!(m.needs_confirm(&Action::Unpair(4), &Change::Button));
    // Unpairing this desktop says so.
    assert!(confirm_text(&m, &Action::Unpair(3)).contains("this desktop"));
    assert!(!confirm_text(&m, &Action::Unpair(4)).contains("this desktop"));
}
