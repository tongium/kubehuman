//! Dev only (`--features screenshot`): drives the UI through a few states and
//! saves a PNG of each to `$KH_SHOT_DIR`. Point it at a mock cluster, never a real one.

use std::path::PathBuf;
use std::time::Duration;

use gpui::{AppContext, AsyncApp, WindowHandle};
use kh_core::{Kind, ResourceRef};

use kh_core::browse::ResType;

use crate::app::{KubeHuman, Page, Popover};
use crate::browse::{CustomTypes, DetailTab};

pub async fn run(handle: WindowHandle<KubeHuman>, cx: &mut AsyncApp) -> anyhow::Result<()> {
    let Some(dir) = std::env::var_os("KH_SHOT_DIR").map(PathBuf::from) else {
        return Ok(());
    };
    let exec = cx.background_executor().clone();
    let wait = |ms| exec.timer(Duration::from_millis(ms));
    // The app starts on ConfigMaps; the keyboard steps below begin on Secrets.
    handle.update(cx, |v, w, cx| v.show_page(Page::Secrets, w, cx))?;
    wait(2500).await;
    let shot = |name: &str, cx: &mut AsyncApp| -> anyhow::Result<()> {
        let img = handle.update(cx, |_, window, _| window.render_to_image())??;
        img.save(dir.join(format!("{name}.png")))?;
        Ok(())
    };
    shot("1-secrets", cx)?;

    // Keyboard K1–K5, through real keystrokes so the keymap and focus are exercised.
    let press = |keys: &'static str, cx: &mut AsyncApp| -> anyhow::Result<()> {
        for k in keys.split(' ') {
            let ks = gpui::Keystroke::parse(k).map_err(|e| anyhow::anyhow!("{e:?}"))?;
            cx.update_window(handle.into(), |_, w, cx| {
                w.dispatch_keystroke(ks, cx);
            })?;
        }
        Ok(())
    };
    let pane = |cx: &mut AsyncApp| handle.update(cx, |v, w, cx| v.pane(w, cx));
    press("down down", cx)?;
    wait(300).await;
    handle.update(cx, |v, _, _| {
        let open = v.store_open.as_ref().map(|o| o.resource.name.clone());
        anyhow::ensure!(
            open.as_deref() == Some("stripe-api"),
            "↓↓ opens the 2nd secret, got {open:?}"
        );
        Ok(())
    })??;
    shot("k1-list-arrows", cx)?;
    press("tab", cx)?;
    wait(200).await;
    anyhow::ensure!(
        pane(cx)? == crate::nav::Pane::Detail,
        "Tab moves to the detail"
    );
    shot("k2-detail-focus", cx)?;
    press("shift-tab shift-tab up", cx)?;
    wait(400).await;
    handle.update(cx, |v, w, cx| {
        anyhow::ensure!(
            v.pane(w, cx) == crate::nav::Pane::Sidebar,
            "⇧⇥⇧⇥ reaches the sidebar"
        );
        anyhow::ensure!(
            v.page == Page::ConfigMaps,
            "↑ in the sidebar shows ConfigMaps"
        );
        Ok(())
    })??;
    shot("k3-sidebar", cx)?;
    press("cmd-1", cx)?;
    wait(1200).await;
    press("down tab right", cx)?;
    wait(400).await;
    handle.update(cx, |v, _, _| {
        anyhow::ensure!(
            v.page == Page::Nodes && v.browse_open.is_some(),
            "⌘1 then ↓ opens a Node"
        );
        anyhow::ensure!(
            v.detail_tab == DetailTab::Yaml,
            "→ in the detail shows YAML"
        );
        Ok(())
    })??;
    shot("k4-detail-tabs", cx)?;
    press("left escape escape", cx)?;
    wait(300).await;
    handle.update(cx, |v, w, cx| {
        anyhow::ensure!(
            v.pane(w, cx) == crate::nav::Pane::List,
            "⎋ in the detail goes to the list"
        );
        anyhow::ensure!(
            v.browse_open.is_none(),
            "⎋ in an empty filter closes the detail"
        );
        Ok(())
    })??;
    press("cmd-/", cx)?;
    wait(300).await;
    shot("k5-shortcuts", cx)?;
    press("escape cmd-i", cx)?;
    wait(1000).await;
    handle.update(cx, |v, _, _| {
        anyhow::ensure!(
            v.popover == Some(Popover::ClusterInfo),
            "⌘I opens Cluster info"
        );
        Ok(())
    })??;
    shot("k6-cluster-info", cx)?;
    press("escape cmd-7", cx)?;
    wait(300).await;
    handle.update(cx, |v, _, cx| {
        v.store_open = None;
        cx.notify();
    })?;

    // Browse spec: each page, expanded children, Summary and YAML.
    let open = |page: Page, res: ResType, key: &'static str, expand: Option<&'static str>| {
        move |v: &mut KubeHuman, w: &mut gpui::Window, cx: &mut gpui::Context<KubeHuman>| {
            v.show_page(page, w, cx);
            if let Some(k) = expand {
                v.expanded.insert(k.into());
            }
            v.open_object(res.clone(), key.into(), cx);
        }
    };
    handle.update(cx, |v, w, cx| v.show_page(Page::Nodes, w, cx))?;
    wait(1200).await;
    handle.update(cx, open(Page::Nodes, ResType::nodes(), "/node-b", None))?;
    wait(300).await;
    shot("b1-nodes", cx)?;
    // Usage (U1–U7): Nodes columns and sort, a Node's pods, Top pods.
    handle.update(cx, |v, _, cx| {
        v.set_node_sort(Some(kh_core::usage::SortBy::Cpu), cx);
        v.open_object(ResType::nodes(), "/node-a".into(), cx);
    })?;
    wait(300).await;
    shot("u0-node-summary", cx)?;
    handle.update(cx, |v, _, cx| v.set_detail_tab(DetailTab::Usage, cx))?;
    wait(1200).await;
    handle.update(cx, |v, _, _| {
        let n = v
            .node_pods
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("node pods should load"))?;
        anyhow::ensure!(
            n.pods.len() == 4 && n.metrics.len() == 5,
            "node-a has 4 pods (got {}) and 5 pod metrics (got {})",
            n.pods.len(),
            n.metrics.len()
        );
        Ok(())
    })??;
    shot("u1-node-usage", cx)?;
    handle.update(cx, |v, w, cx| v.show_page(Page::TopPods, w, cx))?;
    wait(1200).await;
    shot("u3-top-pods", cx)?;
    handle.update(cx, |v, _, cx| {
        v.set_usage_sort(kh_core::usage::SortBy::Memory, cx);
        v.open_object(
            ResType::pods(),
            "payments/payments-api-7f9c6-xk2lp".into(),
            cx,
        );
        v.ensure_visible(cx);
    })?;
    wait(800).await;
    shot("u4-top-pods-open", cx)?;
    handle.update(cx, |v, _, cx| v.set_detail_tab(DetailTab::Usage, cx))?;
    wait(300).await;
    shot("u5-pod-usage", cx)?;
    handle.update(cx, |v, w, cx| v.show_page(Page::Deployments, w, cx))?;
    wait(1200).await;
    handle.update(
        cx,
        open(
            Page::Deployments,
            ResType::pods(),
            "payments/payments-api-7f9c6-xk2lp",
            Some("payments/payments-api"),
        ),
    )?;
    wait(300).await;
    shot("b2-deployments", cx)?;
    // Drag the list edge 150pt right, then show the YAML tab (syntax colours).
    let w = handle.update(cx, |v, _, cx| {
        let w = v.settings.columns.list;
        v.start_resize(crate::settings::Column::List, 500.);
        v.drag_resize(gpui::point(gpui::px(650.), gpui::px(0.)), cx);
        w
    })?;
    wait(200).await;
    shot("b2c-dragging", cx)?;
    handle.update(cx, |v, _, cx| {
        v.end_resize();
        anyhow::ensure!(
            v.settings.columns.list == w + 150.,
            "list column should widen"
        );
        v.set_detail_tab(DetailTab::Yaml, cx);
        Ok(())
    })??;
    wait(300).await;
    shot("b3-yaml", cx)?;
    // A second refresh while one runs is ignored; the icon spins meanwhile.
    handle.update(cx, |v, _, cx| {
        v.request_refresh(cx);
        anyhow::ensure!(v.is_refreshing(), "refresh should be running");
        let generation = v.generation;
        v.request_refresh(cx);
        anyhow::ensure!(
            v.generation == generation,
            "duplicate refresh should be ignored"
        );
        Ok(())
    })??;
    wait(150).await;
    shot("b3a-refreshing", cx)?;
    wait(1500).await;
    handle.update(cx, |v, _, cx| {
        let d = crate::settings::Columns::default().list;
        v.settings.columns.set(crate::settings::Column::List, d);
        cx.notify();
    })?;
    // A selection whose text no longer matches (e.g. after a refresh) must not be applied.
    handle.update(cx, |v, _, cx| {
        v.selection = Some(crate::app::TextSelection {
            field: "yaml/Pod/payments/payments-api-7f9c6-xk2lp".into(),
            key: "YAML".into(),
            text: zeroize::Zeroizing::new("old text".repeat(2000)),
            secret: false,
            anchor: 0,
            head: 15_999,
            dragging: false,
        });
        cx.notify();
    })?;
    wait(300).await;
    shot("b3b-stale-selection", cx)?;
    handle.update(cx, |v, _, cx| {
        v.selection = None;
        cx.notify();
    })?;
    // Logs (L1–L13) on the crash-looping Pod: JSON lines, inspector, filter, previous run.
    handle.update(cx, |v, _, cx| v.set_detail_tab(DetailTab::Logs, cx))?;
    wait(1000).await;
    handle.update(cx, |v, _, _| {
        let l = v
            .logs
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("logs should load"))?;
        anyhow::ensure!(
            l.lines.len() == 240,
            "expected 240 lines, got {}",
            l.lines.len()
        );
        anyhow::ensure!(l.levels_seen, "JSON levels should be detected");
        Ok(())
    })??;
    shot("l1-logs", cx)?;
    handle.update(cx, |v, _, cx| {
        let seq = v.logs.as_ref().and_then(|l| {
            l.shown.iter().copied().find(|&s| {
                l.lines
                    .get((s - l.first_seq) as usize)
                    .is_some_and(|x| x.level == Some(kh_core::logs::Level::Error))
            })
        });
        if let Some(l) = v.logs.as_mut() {
            l.selected = seq;
        }
        cx.notify();
    })?;
    // L8: dragging the inspector's top edge up 160px makes it taller.
    handle.update(cx, |v, _, cx| {
        let col = crate::settings::Column::LogInspector;
        let before = v.settings.columns.get(col);
        v.start_resize(col, 900.);
        v.drag_resize(gpui::point(gpui::px(0.), gpui::px(740.)), cx);
        v.resizing = None;
        let after = v.settings.columns.get(col);
        anyhow::ensure!(after == before + 160., "inspector {before} → {after}");
        Ok(())
    })??;
    wait(300).await;
    shot("l2-inspector", cx)?;
    handle.update(cx, |v, _, cx| {
        v.log_filter.update(cx, |i, cx| i.set_text("stripe", cx));
    })?;
    wait(300).await;
    shot("l3-filter", cx)?;
    // L7: long lines scroll sideways instead of being cut.
    handle.update(cx, |v, _, cx| {
        v.log_filter
            .update(cx, |i, cx| i.set_text("slow query", cx));
    })?;
    wait(400).await;
    handle.update(cx, |v, _, cx| {
        let h = crate::scrollbar::base(&v.log_scroll);
        let max = h.max_offset().x;
        anyhow::ensure!(max > gpui::px(0.), "long log lines should scroll sideways");
        h.set_offset(gpui::point(-max, h.offset().y));
        cx.notify();
        Ok(())
    })??;
    wait(300).await;
    shot("l3b-sideways", cx)?;
    handle.update(cx, |v, _, cx| {
        v.log_filter.update(cx, |i, cx| i.set_text("", cx));
        if let Some(l) = v.logs.as_mut() {
            l.selected = None;
        }
        // L4: the crash-looping container offers its previous run.
        v.restart_logs(|_, prev, _, _| *prev = true, cx);
    })?;
    wait(800).await;
    shot("l4-previous", cx)?;
    handle.update(cx, |v, _, cx| {
        v.restart_logs(
            |_, prev, follow, _| {
                *prev = false;
                *follow = true;
            },
            cx,
        )
    })?;
    wait(2500).await;
    handle.update(cx, |v, _, _| {
        let n = v.logs.as_ref().map_or(0, |l| l.lines.len());
        anyhow::ensure!(n > 240, "follow should stream new lines, have {n}");
        Ok(())
    })??;
    shot("l5-follow", cx)?;
    handle.update(cx, |v, _, cx| v.set_detail_tab(DetailTab::Summary, cx))?;
    handle.update(cx, |v, w, cx| v.show_page(Page::StatefulSets, w, cx))?;
    wait(1200).await;
    handle.update(
        cx,
        open(
            Page::StatefulSets,
            ResType::stateful_sets(),
            "payments/ledger",
            Some("payments/ledger"),
        ),
    )?;
    wait(300).await;
    shot("b4-statefulsets", cx)?;
    // L13: a 403 on pods/log reads "No access to logs".
    handle.update(cx, |v, _, cx| {
        v.open_object(ResType::pods(), "payments/ledger-1".into(), cx);
        v.set_detail_tab(DetailTab::Logs, cx);
    })?;
    wait(800).await;
    handle.update(cx, |v, _, _| {
        let msg = v
            .logs
            .as_ref()
            .and_then(|l| l.error.as_ref())
            .map(|e| e.message.clone());
        anyhow::ensure!(
            msg.as_deref()
                .is_some_and(|m| m.starts_with("No access to logs")),
            "expected a no-access error, got {msg:?}"
        );
        Ok(())
    })??;
    shot("l6-no-access", cx)?;
    handle.update(cx, |v, _, cx| v.set_detail_tab(DetailTab::Summary, cx))?;
    handle.update(cx, |v, w, cx| v.show_page(Page::CronJobs, w, cx))?;
    wait(1200).await;
    handle.update(
        cx,
        open(
            Page::CronJobs,
            ResType::jobs(),
            "payments/nightly-report-29401",
            Some("payments/nightly-report"),
        ),
    )?;
    wait(300).await;
    // B10: a failed Job runs to its Failed condition.
    handle.update(cx, |v, _, _| {
        let job = v
            .opened()
            .map(|(_, o)| kh_core::browse::summary(&o, 0))
            .and_then(|s| s.fields.into_iter().find(|(k, _)| k == "Duration"));
        anyhow::ensure!(
            job.as_ref().is_some_and(|(_, d)| d == "45s"),
            "failed Job should show 45s, got {job:?}"
        );
        Ok(())
    })??;
    handle.update(cx, |v, _, cx| {
        v.expanded.insert("payments/nightly-report".into());
        cx.notify();
    })?;
    wait(200).await;
    shot("b5-cronjobs", cx)?;
    // Cron-timeline T1–T7: the footer icon opens the day timeline; All adds suspended ones.
    handle.update(cx, |v, w, cx| v.open_popover(Popover::CronTimeline, w, cx))?;
    wait(300).await;
    shot("t1-cron-timeline", cx)?;
    handle.update(cx, |v, _, cx| {
        // Timeline tab: all CronJobs, lanes.
        v.cron_timeline.tab = crate::cron_timeline::CronTab::Timeline;
        v.cron_timeline.filter = crate::cron_timeline::CronFilter::All;
        // T11: most frequent first.
        v.cron_timeline.sort = kh_core::cron::LaneSort::Frequency;
        cx.notify();
    })?;
    wait(200).await;
    shot("t7-cron-all", cx)?;
    // T11: longest runs first, with each lane's mean duration.
    handle.update(cx, |v, _, cx| {
        v.cron_timeline.sort = kh_core::cron::LaneSort::Duration;
        cx.notify();
    })?;
    wait(200).await;
    shot("t8-cron-duration", cx)?;
    handle.update(cx, |v, w, cx| {
        v.close_popover(w, cx);
        v.cron_timeline = Default::default();
    })?;
    handle.update(cx, |v, w, cx| v.show_page(Page::Services, w, cx))?;
    wait(1200).await;
    handle.update(
        cx,
        open(
            Page::Services,
            ResType::services(),
            "payments/payments-api",
            None,
        ),
    )?;
    wait(300).await;
    shot("b6-services", cx)?;

    // Volumes V2–V6: usage from node-a, node-b forbidden, one claim not mounted.
    press("cmd-9", cx)?;
    wait(2500).await;
    handle.update(cx, |v, _, cx| {
        anyhow::ensure!(v.page == Page::Volumes, "⌘9 should open Volumes");
        let rows = v.browse_rows(cx);
        let claim = |name: &str| {
            rows.iter()
                .find(|r| r.obj.name == name)
                .map(|r| v.disk(&r.obj))
        };
        use crate::volumes::Disk;
        let pct = |d: Option<Disk>| match d {
            Some(Disk::Known(s)) => s.used_pct().map(|p| p.round()),
            _ => None,
        };
        anyhow::ensure!(
            pct(claim("ledger-data-0")) == Some(92.0),
            "ledger-data-0 at 92%"
        );
        anyhow::ensure!(
            matches!(claim("ledger-wal"), Some(Disk::Known(s)) if s.inodes_high()),
            "ledger-wal should be short of inodes"
        );
        anyhow::ensure!(
            matches!(claim("old-backup"), Some(Disk::NotMounted)),
            "old-backup unmounted"
        );
        anyhow::ensure!(
            matches!(claim("uploads"), Some(Disk::NodeFailed(n)) if n == "node-b"),
            "uploads: node-b refused"
        );
        anyhow::ensure!(
            rows.iter()
                .take(2)
                .map(|r| r.obj.name.as_str())
                .collect::<Vec<_>>()
                == ["ledger-wal", "ledger-data-0"],
            "fullest first, inodes included"
        );
        anyhow::ensure!(
            v.volume_note().as_deref() == Some("Disk usage needs nodes/proxy access."),
            "nodes/proxy note"
        );
        Ok(())
    })??;
    press("down", cx)?;
    wait(500).await;
    shot("v1-volumes", cx)?;
    handle.update(cx, |v, _, cx| {
        v.expanded.clear();
        v.expanded.insert("payments/ledger-wal".into());
        v.open_object(ResType::pvcs(), "payments/ledger-wal".into(), cx)
    })?;
    wait(300).await;
    shot("v2-inodes", cx)?;
    handle.update(cx, |v, _, cx| {
        v.open_object(ResType::pvcs(), "payments/uploads".into(), cx)
    })?;
    wait(300).await;
    shot("v3-node-refused", cx)?;
    handle.update(cx, |v, w, cx| {
        v.show_page(Page::ConfigMaps, w, cx);
        v.open_resource(
            ResourceRef::new(Kind::ConfigMap, "payments", "app-config"),
            None,
            cx,
        );
    })?;
    wait(400).await;
    shot("b7-configmaps", cx)?;
    handle.update(cx, |v, w, cx| v.show_page(Page::CustomResources, w, cx))?;
    wait(1200).await;
    shot("b8-crd-types", cx)?;
    let widget = handle.update(cx, |v, _, _| match v.state().map(|s| &s.custom_types) {
        Some(CustomTypes::Loaded(t, _)) => t.first().cloned(),
        _ => None,
    })?;
    if let Some(widget) = widget {
        handle.update(cx, |v, _, cx| v.set_custom_type(Some(widget.clone()), cx))?;
        wait(1200).await;
        handle.update(cx, |v, _, cx| {
            v.open_object(widget, "payments/blue-widget".into(), cx)
        })?;
        wait(300).await;
        shot("b8b-crd-objects", cx)?;
    } else {
        eprintln!("no custom types loaded");
    }
    handle.update(cx, |v, w, cx| v.show_page(Page::Secrets, w, cx))?;

    handle.update(cx, |v, _, cx| {
        let r = ResourceRef::new(Kind::Secret, "payments", "db-credentials");
        v.open_resource(r, None, cx);
        v.toggle_reveal("DB_USER", cx);
    })?;
    wait(600).await;
    shot("2-secret-detail", cx)?;

    // Copy a binary value: the clipboard should hold its base64 (R8).
    handle.update(cx, |v, _, cx| {
        let r = ResourceRef::new(Kind::Secret, "payments", "tls-cert");
        let value = v
            .snapshot()
            .and_then(|s| s.secret(&r).cloned())
            .and_then(|s| {
                s.data
                    .iter()
                    .find(|(k, _)| k == "tls.key")
                    .map(|(_, v)| v.clone())
            });
        if let Some(value) = value {
            v.copy_secret("tls.key".into(), value, cx);
        }
    })?;
    wait(300).await;

    // Typing in the sidebar field from another page opens Search.
    handle.update(cx, |v, w, cx| {
        v.show_page(Page::ConfigMaps, w, cx);
        v.search_input
            .update(cx, |i, cx| i.set_text("postgres", cx));
    })?;
    wait(800).await;
    handle.update(cx, |v, _, cx| {
        let r = ResourceRef::new(Kind::Deployment, "payments", "payments-api");
        v.open_resource(r, Some("DB_HOST".into()), cx);
    })?;
    wait(600).await;
    shot("3-search", cx)?;
    handle.update(cx, |v, _, cx| v.set_search_in(kh_core::SearchIn::Env, cx))?;
    wait(600).await;
    shot("3a-search-env", cx)?;
    handle.update(cx, |v, _, cx| v.set_search_in(kh_core::SearchIn::All, cx))?;
    wait(600).await;

    // Find by IP (IP1–IP4): a partial IP lists Pods, then opening one shows its detail.
    handle.update(cx, |v, _, cx| {
        v.search_input.update(cx, |i, cx| i.set_text("10.42.", cx))
    })?;
    wait(800).await;
    handle.update(cx, |v, _, _| {
        anyhow::ensure!(
            v.results.ip_hits.len() >= 2,
            "partial IP should match several pods"
        );
        anyhow::Ok(())
    })??;
    shot("3c-ip-search", cx)?;
    handle.update(cx, |v, _, cx| {
        let e = v.results.ip_hits[0].entry.clone();
        v.open_ip_entry(&e, cx);
    })?;
    wait(1200).await;
    shot("3d-ip-open", cx)?;
    handle.update(cx, |v, _, cx| {
        v.search_input
            .update(cx, |i, cx| i.set_text("10.96.12.4", cx));
        v.set_search_in(kh_core::SearchIn::Ips, cx);
    })?;
    wait(800).await;
    shot("3e-ip-service", cx)?;

    // Find by name (N1–N3): part of a name finds workloads and their Pods.
    handle.update(cx, |v, _, cx| {
        v.search_input
            .update(cx, |i, cx| i.set_text("payments-api", cx));
        v.set_search_in(kh_core::SearchIn::Names, cx);
    })?;
    wait(800).await;
    handle.update(cx, |v, _, _| {
        anyhow::ensure!(
            v.results
                .groups
                .iter()
                .all(|g| g.name_match.is_some() && g.hits.is_empty())
                && !v.results.groups.is_empty(),
            "Names should list name matches only"
        );
        anyhow::Ok(())
    })??;
    shot("3f-name-search", cx)?;
    handle.update(cx, |v, _, cx| {
        v.set_search_in(kh_core::SearchIn::All, cx);
        v.search_input
            .update(cx, |i, cx| i.set_text("postgres", cx));
    })?;
    wait(600).await;

    // R17: a selection inside a ConfigMap value, then ⌘C.
    handle.update(cx, |v, _, cx| {
        let r = ResourceRef::new(Kind::ConfigMap, "payments", "app-config");
        v.open_resource(r, Some("DB_HOST".into()), cx);
        let text = "postgres.payments.svc".to_string();
        v.selection = Some(crate::app::TextSelection {
            field: "configmap/payments/app-config/DB_HOST".into(),
            key: "DB_HOST".into(),
            text: zeroize::Zeroizing::new(text),
            secret: false,
            anchor: 0,
            head: 8,
            dragging: false,
        });
        v.copy_selection(cx);
        cx.notify();
    })?;
    wait(400).await;
    shot("3b-selection", cx)?;

    handle.update(cx, |v, _, cx| {
        v.toggle_secret_values(cx);
        v.search_input.update(cx, |i, cx| i.set_text("fake", cx));
    })?;
    wait(800).await;
    shot("4-search-secret-values", cx)?;
    // Esc in the search field clears it and returns to the page before Search.
    handle.update(cx, |v, w, cx| {
        v.toggle_secret_values(cx);
        v.clear_search(w, cx);
        anyhow::ensure!(
            v.page == Page::ConfigMaps,
            "Esc should return to ConfigMaps"
        );
        Ok(())
    })??;
    wait(300).await;
    shot("4b-search-cleared", cx)?;

    handle.update(cx, |v, w, cx| v.open_popover(Popover::Context, w, cx))?;
    wait(500).await;
    shot("5-context-picker", cx)?;

    handle.update(cx, |v, w, cx| {
        v.close_popover(w, cx);
        v.open_popover(Popover::Namespace, w, cx);
    })?;
    wait(500).await;
    shot("6-namespace-picker", cx)?;

    // Settings sheet: auto-refresh, clipboard auto-clear, column reset.
    handle.update(cx, |v, w, cx| {
        v.close_popover(w, cx);
        v.settings.columns.list += 40.;
        v.open_popover(Popover::Settings, w, cx);
        v.set_refresh_interval(30, cx);
        v.toggle_clear_clipboard(cx);
        v.set_keep_running(true, cx);
        v.reset_settings(w, cx);
        anyhow::ensure!(v.confirm_reset, "first reset click asks to confirm");
        Ok(())
    })??;
    wait(300).await;
    shot("6b-settings", cx)?;
    anyhow::ensure!(
        crate::settings::Settings::load().keep_running,
        "keep in dock is saved"
    );
    handle.update(cx, |v, w, cx| {
        v.reset_columns(cx);
        anyhow::ensure!(
            v.settings.columns == crate::settings::Columns::default(),
            "reset restores default widths"
        );
        v.set_refresh_interval(0, cx);
        v.toggle_clear_clipboard(cx);
        v.set_keep_running(false, cx);
        v.close_popover(w, cx);
        anyhow::ensure!(v.popover.is_none(), "settings should close");
        anyhow::ensure!(!v.confirm_reset, "closing settings cancels the reset");
        Ok(())
    })??;

    // Settings → Clear cache swaps in a fresh view on the same context.
    let before = handle.update(cx, |v, w, cx| {
        v.clear_cache(w, cx);
        cx.entity_id()
    })?;
    wait(1500).await;
    handle.update(cx, |v, _, cx| {
        anyhow::ensure!(cx.entity_id() != before, "clear cache rebuilds the view");
        anyhow::ensure!(
            v.context.as_deref() == Some("demo-cluster"),
            "clear cache keeps the context"
        );
        anyhow::ensure!(v.state().is_some_and(|s| s.complete), "reloaded");
        Ok(())
    })??;
    shot("6c-cache-cleared", cx)?;

    handle.update(cx, |v, w, cx| {
        v.close_popover(w, cx);
        v.set_context("offline-cluster".into(), w, cx);
    })?;
    wait(2500).await;
    shot("7-unreachable", cx)?;

    handle.update(cx, |v, w, cx| v.set_context("needs-plugin".into(), w, cx))?;
    wait(2500).await;
    shot("8-plugin-missing", cx)?;

    handle.update(cx, |v, w, cx| {
        v.set_context("demo-cluster".into(), w, cx);
        v.set_scope(kh_core::NamespaceScope::All, cx);
        v.show_page(Page::Secrets, w, cx);
        v.refresh(cx);
    })?;
    wait(1500).await;
    shot("9-all-namespaces", cx)?;

    handle.update(cx, |v, w, cx| {
        v.show_page(Page::Deployments, w, cx);
        v.expanded.insert("payments/payments-api".into());
    })?;
    wait(1500).await;
    shot("b9-all-ns-deployments", cx)?;

    cx.update(|cx| cx.quit());
    Ok(())
}
