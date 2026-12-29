//! Edits and kubeconfig changes ([manage spec](../../../intent/manage/spec.md)), and
//! suspend and scale ([workload-actions spec](../../../intent/workload-actions/spec.md)).

use std::sync::Arc;

use futures::StreamExt;
use gpui::{
    AnyElement, AppContext, Context, Entity, Focusable, FontWeight, MouseButton, Subscription,
    Task, Window, div, prelude::*, px,
};
use kh_core::browse::{RawObject, ResType};
use kh_core::diagnose::Revision;
use kh_core::{ConfigValue, Kind, NamespaceScope, ResourceRef};
use kh_kube::KhError;
use kh_kube::browse::{ListEvent, ListRequest};
use kh_kube::diagnose::RollBack;
use kh_kube::manage::{ImageEdit, KeyDelete, KeyEdit, ScaleEdit};
use serde_json::Value;
use zeroize::Zeroizing;

use crate::app::KubeHuman;
use crate::editor::{Editor, EditorEvent};
use crate::input::{InputEvent, TextInput};
use crate::theme::{MONO, Theme};
use crate::ui::{self, ButtonKind};

#[derive(Clone, PartialEq, Eq)]
pub enum EditTarget {
    /// M4: an object's YAML, in a modal.
    Yaml {
        res: ResType,
        namespace: Option<String>,
        name: String,
    },
    /// M8: one key of a ConfigMap or Secret; `None` adds a key (M8a).
    Key(ResourceRef, Option<String>),
    /// M8b, M12, M13: a one-click change; only the confirm is shown.
    Action(Action),
    /// Set-image SI1: one container's image in a Deployment, StatefulSet or CronJob.
    Image {
        res: ResType,
        namespace: String,
        name: String,
        container: String,
        /// The image the Summary showed.
        current: String,
    },
    /// Workload-actions WA4: a Deployment's or StatefulSet's replicas, typed in the confirm.
    Scale {
        res: ResType,
        namespace: String,
        name: String,
        /// The count shown when the dialog opened.
        current: i32,
        /// WA8: whether a rollout watch can follow it.
        watch: bool,
    },
}

#[derive(Clone, PartialEq, Eq)]
pub enum Action {
    /// M8b.
    DeleteKey {
        r: ResourceRef,
        key: String,
        binary: bool,
    },
    /// M12: a Deployment or StatefulSet.
    Restart {
        res: ResType,
        namespace: String,
        name: String,
    },
    /// M13: a CronJob.
    RunNow { namespace: String, name: String },
    /// Workload-actions WA1: suspends a CronJob, or resumes it.
    Suspend {
        namespace: String,
        name: String,
        suspend: bool,
    },
    /// Diagnose DG4: a Deployment, to an earlier revision.
    RollBack {
        namespace: String,
        name: String,
        to: Revision,
        /// The current one.
        from: Revision,
    },
    /// M11: a kubeconfig context (not a cluster write).
    DeleteContext { name: String },
    /// Exec X2: a shell in a container.
    OpenShell {
        namespace: String,
        pod: String,
        container: String,
    },
}

impl Action {
    /// The confirm's title, button, action line and object.
    fn describe(&self) -> (&'static str, &'static str, String, String) {
        match self {
            Action::DeleteKey { r, key, .. } => (
                "Delete this key?",
                "Delete",
                format!("Delete key {key} from {}", r.kind.label()),
                format!("{}/{}", r.namespace, r.name),
            ),
            Action::Restart {
                res,
                namespace,
                name,
            } => (
                if res.kind == "StatefulSet" {
                    "Restart this StatefulSet?"
                } else {
                    "Restart this Deployment?"
                },
                "Restart",
                format!("Restart {} (rolls out new pods)", res.kind),
                format!("{namespace}/{name}"),
            ),
            Action::RollBack {
                namespace,
                name,
                to,
                ..
            } => (
                "Roll back this Deployment?",
                "Roll back",
                format!(
                    "Roll back to revision {} (ConfigMaps and Secrets don't go back)",
                    to.number
                ),
                format!("{namespace}/{name}"),
            ),
            Action::DeleteContext { name } => (
                "Delete this context?",
                "Delete",
                "Remove it from the kubeconfig (its cluster and user stay)".into(),
                name.clone(),
            ),
            Action::RunNow { namespace, name } => (
                "Run this CronJob now?",
                "Run now",
                "Create a Job from CronJob".into(),
                format!("{namespace}/{name}"),
            ),
            Action::Suspend {
                namespace,
                name,
                suspend,
            } => {
                let (title, button, action) = if *suspend {
                    (
                        "Suspend this CronJob?",
                        "Suspend",
                        "Suspend CronJob (no new runs start; running Jobs continue)",
                    )
                } else {
                    (
                        "Resume this CronJob?",
                        "Resume",
                        "Resume CronJob (a run missed while suspended can start right away)",
                    )
                };
                (title, button, action.into(), format!("{namespace}/{name}"))
            }
            Action::OpenShell {
                namespace,
                pod,
                container,
            } => (
                "Open a shell in this container?",
                "Open shell",
                format!("Run a shell in container {container} (it can change the container)"),
                format!("{namespace}/{pod}"),
            ),
        }
    }
}

/// M1: what Save will send once confirmed. No `Debug`: it can hold a secret.
enum Pending {
    Yaml(Value),
    Key {
        key: String,
        value: Zeroizing<String>,
    },
    Action,
    /// Set-image SI4.
    Image(String),
    /// Workload-actions WA4: the count is read from the field when it's sent.
    Scale,
}

/// The one open editor.
pub struct EditSession {
    pub target: EditTarget,
    /// M3: writes go to the context the edit was opened in.
    pub context: String,
    /// `None` while the YAML loads (M4).
    pub editor: Option<Entity<Editor>>,
    /// M8a: the new key's name.
    pub key_input: Option<Entity<TextInput>>,
    pub load_error: Option<String>,
    /// M6: the object as fetched (YAML).
    original: Option<Arc<RawObject>>,
    /// M9: the ConfigMap's or Secret's `resourceVersion` when the edit opened.
    resource_version: Option<String>,
    pending: Option<Pending>,
    pub saving: bool,
    pub error: Option<String>,
    /// M4, M8: shown in the full-size modal, not inline.
    full: bool,
    /// Workload-actions WA6: the autoscaler that targets the object being scaled.
    autoscaler: Option<String>,
    _task: Option<Task<()>>,
    _subs: Vec<Subscription>,
}

impl EditSession {
    pub fn confirming(&self) -> bool {
        self.pending.is_some()
    }
}

impl KubeHuman {
    /// M8: the open inline editor for this key, if any.
    pub fn editing_key(&self, r: &ResourceRef, key: Option<&str>) -> Option<&EditSession> {
        self.edit.as_ref().filter(|e| match &e.target {
            EditTarget::Key(er, ek) => !e.full && er == r && ek.as_deref() == key,
            _ => false,
        })
    }

    /// Set-image SI2: the open image field for this container of this object, if any.
    pub fn editing_image(&self, res: &ResType, key: &str, container: &str) -> Option<&EditSession> {
        self.edit.as_ref().filter(|e| match &e.target {
            EditTarget::Image {
                res: r,
                namespace,
                name,
                container: c,
                ..
            } => r == res && c == container && format!("{namespace}/{name}") == key,
            _ => false,
        })
    }

    /// The edit modal or the confirm covers the panes: their keys wait.
    pub(crate) fn modal_open(&self) -> bool {
        self.edit.as_ref().is_some_and(|e| e.confirming() || e.full)
    }

    /// M4, M8: the full-size modal's session, if one is open.
    pub fn editing_full(&self) -> Option<&EditSession> {
        self.edit.as_ref().filter(|e| e.full)
    }

    /// M8: moves an inline key edit to the full-size modal, with its text.
    fn expand_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.edit.as_mut().filter(|e| !e.saving) else {
            return;
        };
        let Some(editor) = edit.editor.clone() else {
            return;
        };
        edit.full = true;
        editor.update(cx, |e, cx| e.show_line_numbers(cx));
        // A new key still needs its name first.
        match &edit.key_input {
            Some(i) if i.read(cx).text().is_empty() => window.focus(&i.focus_handle(cx), cx),
            _ => window.focus(&editor.focus_handle(cx), cx),
        }
        cx.notify();
    }

    /// Closes an inline editor once its ConfigMap or Secret is no longer shown.
    /// The full-size modal stays until it's closed.
    pub(crate) fn drop_stale_edit(&mut self) {
        let stale = match self.edit.as_ref().filter(|e| !e.full).map(|e| &e.target) {
            Some(EditTarget::Key(r, _)) => {
                self.browse_open.is_some() || !self.open().is_some_and(|o| &o.resource == r)
            }
            // SI7: only while its object's Summary is shown.
            Some(EditTarget::Image {
                res,
                namespace,
                name,
                ..
            }) => {
                self.detail_tab != crate::browse::DetailTab::Summary
                    || !self
                        .browse_open
                        .as_ref()
                        .is_some_and(|o| &o.res == res && o.key == format!("{namespace}/{name}"))
            }
            _ => false,
        };
        if stale {
            self.edit = None;
        }
    }

    /// M4: opens the YAML modal for an object, fetching it fresh.
    pub fn start_yaml_edit(
        &mut self,
        res: ResType,
        namespace: Option<String>,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(ctx), Some(configs)) = (self.context.clone(), self.configs.clone()) else {
            return;
        };
        // M4: only some kinds.
        if !res.yaml_editable() {
            return;
        }
        self.selection = None;
        let target = EditTarget::Yaml {
            res: res.clone(),
            namespace: namespace.clone(),
            name: name.clone(),
        };
        let rx = self
            .backend
            .get_object(&configs, ctx.clone(), res, namespace, name);
        let t = target.clone();
        let task = cx.spawn_in(window, async move |this, cx| {
            let res = rx.await.unwrap_or_else(|_| {
                Err(KhError::new(
                    kh_kube::ErrorKind::Other,
                    "The request stopped.",
                ))
            });
            let _ = this.update_in(cx, |this, w, cx| this.yaml_loaded(t, res, w, cx));
        });
        // Esc reaches Dismiss on the root until the editor is ready.
        window.focus(&self.focus, cx);
        self.edit = Some(EditSession {
            target,
            context: ctx,
            editor: None,
            key_input: None,
            load_error: None,
            original: None,
            resource_version: None,
            pending: None,
            saving: false,
            error: None,
            full: true,
            autoscaler: None,
            _task: Some(task),
            _subs: Vec::new(),
        });
        cx.notify();
    }

    fn yaml_loaded(
        &mut self,
        target: EditTarget,
        res: Result<Arc<RawObject>, KhError>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.edit.as_ref().is_some_and(|e| e.target == target) {
            return;
        }
        let loaded = match res {
            Ok(obj) => {
                let yaml = Zeroizing::new(obj.yaml());
                let editor = cx.new(|cx| Editor::new(yaml, false, cx).with_yaml());
                let sub = editor_sub(&editor, window, cx);
                window.focus(&editor.focus_handle(cx), cx);
                Ok((obj, editor, sub))
            }
            Err(e) => Err(e.to_string()),
        };
        let Some(edit) = self.edit.as_mut() else {
            return;
        };
        match loaded {
            Ok((obj, editor, sub)) => {
                edit.original = Some(obj);
                edit.editor = Some(editor);
                edit._subs.push(sub);
            }
            Err(e) => edit.load_error = Some(e),
        }
        edit._task = None;
        cx.notify();
    }

    /// M8, M8a: opens an editor for one key, or for a new key (`key: None`): inline, or
    /// in the full-size modal if the value is long.
    pub fn start_key_edit(
        &mut self,
        r: ResourceRef,
        key: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ctx) = self.context.clone() else {
            return;
        };
        let Some(snap) = self.snapshot() else { return };
        let (text, version, secret) = match r.kind {
            Kind::Secret => {
                let Some(s) = snap.secret(&r).cloned() else {
                    return;
                };
                let text = match &key {
                    None => Zeroizing::new(String::new()),
                    Some(k) => match s.data.iter().find(|(n, _)| n == k) {
                        Some((_, v)) if !v.is_binary() => v.revealed_text(),
                        _ => return,
                    },
                };
                (text, s.resource_version.clone(), true)
            }
            Kind::ConfigMap => {
                let Some(c) = snap.config_map(&r).cloned() else {
                    return;
                };
                let text = match &key {
                    None => String::new(),
                    Some(k) => match c.data.iter().find(|(n, _)| n == k) {
                        Some((_, ConfigValue::Text(v))) => v.clone(),
                        _ => return,
                    },
                };
                (Zeroizing::new(text), c.resource_version.clone(), false)
            }
            _ => return,
        };
        self.selection = None;
        let full = kh_core::syntax::is_long(&text);
        let editor = cx.new(|cx| {
            let mut e = Editor::new(text, secret, cx);
            e.detect_syntax(key.as_deref().unwrap_or_default(), cx);
            if full {
                e.show_line_numbers(cx);
            }
            e
        });
        let mut subs = vec![editor_sub(&editor, window, cx)];
        let key_input = key.is_none().then(|| {
            let input = cx.new(|cx| TextInput::new("Key name", cx));
            let ed = editor.clone();
            subs.push(cx.subscribe_in(
                &input,
                window,
                move |this, input, ev: &InputEvent, w, cx| match ev {
                    InputEvent::Confirm | InputEvent::Down => {
                        w.focus(&ed.focus_handle(cx), cx);
                    }
                    InputEvent::Cancel => this.cancel_edit(w, cx),
                    InputEvent::Changed => {
                        let name = input.read(cx).text().trim().to_string();
                        ed.update(cx, |e, cx| e.detect_syntax(&name, cx));
                        if let Some(e) = this.edit.as_mut() {
                            e.error = None;
                        }
                        cx.notify();
                    }
                    InputEvent::Up => {}
                },
            ));
            window.focus(&input.focus_handle(cx), cx);
            input
        });
        if key_input.is_none() {
            window.focus(&editor.focus_handle(cx), cx);
        }
        self.edit = Some(EditSession {
            target: EditTarget::Key(r, key),
            context: ctx,
            editor: Some(editor),
            key_input,
            load_error: None,
            original: None,
            resource_version: version,
            pending: None,
            saving: false,
            error: None,
            full,
            autoscaler: None,
            _task: None,
            _subs: subs,
        });
        cx.notify();
    }

    /// Set-image SI1–SI2: opens the image field for one container, with its tag selected.
    pub fn start_image_edit(
        &mut self,
        target: EditTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(ctx) = self.context.clone() else {
            return;
        };
        if self.edit.as_ref().is_some_and(|e| e.saving) {
            return;
        }
        let EditTarget::Image { current, .. } = &target else {
            return;
        };
        let current = current.clone();
        self.selection = None;
        let input = cx.new(|cx| {
            let mut i = TextInput::new("Image", cx);
            i.set_text(current.clone(), cx);
            if let Some(r) = kh_core::manage::image_tag_range(&current) {
                i.select(r, cx);
            }
            i
        });
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, w, cx| match ev {
            InputEvent::Confirm => this.request_save(w, cx),
            InputEvent::Cancel => this.cancel_edit(w, cx),
            InputEvent::Changed => {
                if let Some(e) = this.edit.as_mut() {
                    e.error = None;
                }
                cx.notify();
            }
            InputEvent::Up | InputEvent::Down => {}
        });
        window.focus(&input.focus_handle(cx), cx);
        self.edit = Some(EditSession {
            target,
            context: ctx,
            editor: None,
            key_input: Some(input),
            load_error: None,
            original: None,
            resource_version: None,
            pending: None,
            saving: false,
            error: None,
            full: false,
            autoscaler: None,
            _task: None,
            _subs: vec![sub],
        });
        cx.notify();
    }

    /// M8b, M12, M13: asks to confirm a one-click change.
    pub fn start_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ctx) = self.context.clone() else {
            return;
        };
        if self.edit.as_ref().is_some_and(|e| e.saving) {
            return;
        }
        let resource_version = match &action {
            Action::DeleteKey { r, .. } => self.snapshot().and_then(|s| match r.kind {
                Kind::Secret => s.secret(r).and_then(|o| o.resource_version.clone()),
                Kind::ConfigMap => s.config_map(r).and_then(|o| o.resource_version.clone()),
                _ => None,
            }),
            _ => None,
        };
        self.selection = None;
        window.focus(&self.focus, cx);
        self.edit = Some(EditSession {
            target: EditTarget::Action(action),
            context: ctx,
            editor: None,
            key_input: None,
            load_error: None,
            original: None,
            resource_version,
            pending: Some(Pending::Action),
            saving: false,
            error: None,
            full: false,
            autoscaler: None,
            _task: None,
            _subs: Vec::new(),
        });
        cx.notify();
    }

    /// Workload-actions WA4: opens the Scale dialog, and looks for an autoscaler (WA6).
    fn start_scale(&mut self, target: EditTarget, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(ctx), Some(configs)) = (self.context.clone(), self.configs.clone()) else {
            return;
        };
        if self.edit.as_ref().is_some_and(|e| e.saving) {
            return;
        }
        let EditTarget::Scale {
            res,
            namespace,
            name,
            current,
            ..
        } = &target
        else {
            return;
        };
        self.selection = None;
        let input = cx.new(|cx| {
            let mut i = TextInput::new("Replicas", cx);
            let text = current.to_string();
            let len = text.len();
            i.set_text(text, cx);
            i.select(0..len, cx);
            i
        });
        let sub = cx.subscribe_in(&input, window, |this, input, ev: &InputEvent, w, cx| {
            let step = match ev {
                InputEvent::Confirm => return this.confirm_save(w, cx),
                InputEvent::Cancel => return this.cancel_edit(w, cx),
                InputEvent::Changed => {
                    if let Some(e) = this.edit.as_mut() {
                        e.error = None;
                    }
                    return cx.notify();
                }
                InputEvent::Up => 1,
                InputEvent::Down => -1,
            };
            input.update(cx, |i, cx| {
                if let Ok(n) = i.text().trim().parse::<i32>() {
                    i.set_text(n.saturating_add(step).max(0).to_string(), cx);
                }
            });
        });
        let mut rx = self.backend.list(
            &configs,
            ListRequest {
                context: ctx.clone(),
                scope: NamespaceScope::for_context(Some(namespace)),
                res: ResType::autoscalers(),
                fallback: Vec::new(),
                field_selector: None,
            },
        );
        let (t, kind, name) = (target.clone(), res.kind.clone(), name.clone());
        let task = cx.spawn(async move |this, cx| {
            // A failed read only means no warning.
            while let Some(ev) = rx.next().await {
                let ListEvent::Items(hpas) = ev else {
                    continue;
                };
                let Some(hpa) = kh_core::manage::autoscaler_for(&hpas, &kind, &name) else {
                    continue;
                };
                let hpa = hpa.to_string();
                let _ = this.update(cx, |this, cx| {
                    if let Some(e) = this.edit.as_mut().filter(|e| e.target == t) {
                        e.autoscaler = Some(hpa);
                        cx.notify();
                    }
                });
                break;
            }
        });
        window.focus(&input.focus_handle(cx), cx);
        self.edit = Some(EditSession {
            target,
            context: ctx,
            editor: None,
            key_input: Some(input),
            load_error: None,
            original: None,
            resource_version: None,
            pending: Some(Pending::Scale),
            saving: false,
            error: None,
            full: false,
            autoscaler: None,
            _task: Some(task),
            _subs: vec![sub],
        });
        cx.notify();
    }

    pub fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.edit.as_ref().is_some_and(|e| e.saving) {
            return;
        }
        if self.edit.take().is_some() {
            self.focus_pane(crate::nav::Pane::Detail, window, cx);
            cx.notify();
        }
    }

    /// Esc: leaves the confirm, or else closes the editor. `false` if none is open.
    pub(crate) fn escape_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match self.edit.as_ref() {
            None => false,
            Some(e) if e.confirming() => {
                self.cancel_confirm(window, cx);
                true
            }
            Some(_) => {
                self.cancel_edit(window, cx);
                true
            }
        }
    }

    /// M1, M5, M8a: checks the edit and asks for confirmation. Nothing is sent yet.
    pub fn request_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let existing: Vec<String> = match self.edit.as_ref().map(|e| &e.target) {
            Some(EditTarget::Key(r, None)) => self.key_names(r),
            _ => Vec::new(),
        };
        let Some(edit) = self
            .edit
            .as_mut()
            .filter(|e| !e.saving && e.pending.is_none())
        else {
            return;
        };
        if let EditTarget::Image { current, .. } = &edit.target {
            let image = edit
                .key_input
                .as_ref()
                .map(|i| i.read(cx).text().trim().to_string())
                .unwrap_or_default();
            if let Err(e) = kh_core::manage::check_image(&image, current) {
                edit.error = Some(e);
                cx.notify();
                return;
            }
            edit.error = None;
            edit.pending = Some(Pending::Image(image));
            window.focus(&self.focus, cx);
            cx.notify();
            return;
        }
        let Some(editor) = edit.editor.clone() else {
            return;
        };
        let pending = match &edit.target {
            EditTarget::Action(_) | EditTarget::Image { .. } | EditTarget::Scale { .. } => return,
            EditTarget::Yaml { .. } => {
                let Some(original) = edit.original.clone() else {
                    return;
                };
                let text = editor.read(cx).text_zeroizing();
                match kh_core::manage::parse_edit(&text, &original.body) {
                    Ok(body) => Pending::Yaml(body),
                    Err(e) => {
                        edit.error = Some(e);
                        cx.notify();
                        return;
                    }
                }
            }
            EditTarget::Key(_, key) => {
                let key = match key {
                    Some(k) => k.clone(),
                    None => {
                        let name = edit
                            .key_input
                            .as_ref()
                            .map(|i| i.read(cx).text().trim().to_string())
                            .unwrap_or_default();
                        if let Err(e) = kh_core::manage::check_new_key(
                            &name,
                            existing.iter().map(String::as_str),
                        ) {
                            edit.error = Some(e);
                            cx.notify();
                            return;
                        }
                        name
                    }
                };
                Pending::Key {
                    key,
                    value: editor.read(cx).text_zeroizing(),
                }
            }
        };
        edit.error = None;
        edit.pending = Some(pending);
        // Esc reaches Dismiss on the root, which leaves the confirm.
        window.focus(&self.focus, cx);
        cx.notify();
    }

    pub fn cancel_confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(edit) = self.edit.as_mut().filter(|e| !e.saving) else {
            return;
        };
        // An action has no editor to go back to.
        if matches!(
            edit.target,
            EditTarget::Action(_) | EditTarget::Scale { .. }
        ) {
            self.cancel_edit(window, cx);
            return;
        }
        edit.pending = None;
        if let Some(editor) = &edit.editor {
            window.focus(&editor.focus_handle(cx), cx);
        } else if let Some(input) = &edit.key_input {
            window.focus(&input.focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// M1: the user confirmed; send it to the edit's own context (M3).
    pub fn confirm_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(configs) = self.configs.clone() else {
            return;
        };
        let Some(edit) = self.edit.as_mut().filter(|e| !e.saving) else {
            return;
        };
        if let EditTarget::Action(Action::DeleteContext { name }) = &edit.target {
            // M11: a local file change; the dialog closes at once, so a second click
            // finds nothing to confirm.
            let name = name.clone();
            self.edit = None;
            self.delete_context(name, cx);
            return;
        }
        if let EditTarget::Action(Action::OpenShell {
            namespace,
            pod,
            container,
        }) = &edit.target
        {
            // Exec X2: done once confirmed, in the dialog's own context (M3).
            let (ctx, ns, pod, c) = (
                edit.context.clone(),
                namespace.clone(),
                pod.clone(),
                container.clone(),
            );
            self.edit = None;
            self.open_shell(ctx, ns, pod, c, window, cx);
            return;
        }
        // Workload-actions WA5: a bad count keeps the dialog open.
        let mut replicas = 0;
        if let EditTarget::Scale { current, .. } = &edit.target {
            let text = edit
                .key_input
                .as_ref()
                .map(|i| i.read(cx).text().to_string())
                .unwrap_or_default();
            match kh_core::manage::check_replicas(&text, *current) {
                Ok(n) => replicas = n,
                Err(e) => {
                    edit.error = Some(e);
                    cx.notify();
                    return;
                }
            }
        }
        let Some(pending) = edit.pending.take() else {
            return;
        };
        let ctx = edit.context.clone();
        let rx = match (&edit.target, pending) {
            (EditTarget::Yaml { res, .. }, Pending::Yaml(body)) => {
                self.backend
                    .replace_object(&configs, ctx, res.clone(), body)
            }
            (EditTarget::Key(r, _), Pending::Key { key, value }) => self.backend.set_key(
                &configs,
                KeyEdit {
                    kind: r.kind,
                    context: ctx,
                    namespace: r.namespace.clone(),
                    name: r.name.clone(),
                    key,
                    value,
                    resource_version: edit.resource_version.clone(),
                },
            ),
            (
                EditTarget::Image {
                    res,
                    namespace,
                    name,
                    container,
                    current,
                },
                Pending::Image(image),
            ) => self.backend.set_image(
                &configs,
                ImageEdit {
                    context: ctx,
                    res: res.clone(),
                    namespace: namespace.clone(),
                    name: name.clone(),
                    container: container.clone(),
                    image,
                    current: current.clone(),
                },
            ),
            (
                EditTarget::Scale {
                    res,
                    namespace,
                    name,
                    current,
                    ..
                },
                Pending::Scale,
            ) => self.backend.scale(
                &configs,
                ScaleEdit {
                    context: ctx,
                    res: res.clone(),
                    namespace: namespace.clone(),
                    name: name.clone(),
                    replicas,
                    current: *current,
                },
            ),
            (EditTarget::Action(action), Pending::Action) => match action {
                Action::DeleteKey { r, key, binary } => self.backend.delete_key(
                    &configs,
                    KeyDelete {
                        kind: r.kind,
                        context: ctx,
                        namespace: r.namespace.clone(),
                        name: r.name.clone(),
                        key: key.clone(),
                        binary: *binary,
                        resource_version: edit.resource_version.clone(),
                    },
                ),
                Action::Restart {
                    res,
                    namespace,
                    name,
                } => self.backend.restart(
                    &configs,
                    ctx,
                    res.clone(),
                    namespace.clone(),
                    name.clone(),
                ),
                Action::RunNow { namespace, name } => {
                    self.backend
                        .run_cron_job(&configs, ctx, namespace.clone(), name.clone())
                }
                Action::Suspend {
                    namespace,
                    name,
                    suspend,
                } => self.backend.set_suspend(
                    &configs,
                    ctx,
                    namespace.clone(),
                    name.clone(),
                    *suspend,
                ),
                Action::RollBack {
                    namespace,
                    name,
                    to,
                    from,
                } => self.backend.roll_back(
                    &configs,
                    RollBack {
                        context: ctx,
                        namespace: namespace.clone(),
                        name: name.clone(),
                        replica_set: to.replica_set.clone(),
                        shown: from.number,
                    },
                ),
                Action::DeleteContext { .. } | Action::OpenShell { .. } => return,
            },
            _ => return,
        };
        edit.saving = true;
        let target = edit.target.clone();
        edit._task = Some(cx.spawn(async move |this, cx| {
            let res = rx.await.unwrap_or_else(|_| {
                Err(KhError::new(
                    kh_kube::ErrorKind::Other,
                    "The request stopped.",
                ))
            });
            let _ = this.update(cx, |this, cx| this.edit_saved(target, replicas, res, cx));
        }));
        cx.notify();
    }

    fn edit_saved(
        &mut self,
        target: EditTarget,
        replicas: i32,
        res: Result<Option<String>, KhError>,
        cx: &mut Context<Self>,
    ) {
        let Some(edit) = self.edit.as_mut().filter(|e| e.target == target) else {
            return;
        };
        let created = match res {
            Ok(created) => created,
            Err(e) => {
                edit.saving = false;
                edit.error = Some(e.to_string());
                // An action's error shows in its confirm, which stays open to retry.
                match edit.target {
                    EditTarget::Action(_) => edit.pending = Some(Pending::Action),
                    EditTarget::Scale { .. } => edit.pending = Some(Pending::Scale),
                    _ => {}
                }
                cx.notify();
                return;
            }
        };
        let same_context = self.context.as_deref() == Some(edit.context.as_str());
        let edit_context = edit.context.clone();
        self.edit = None;
        match target {
            EditTarget::Yaml { res, name, .. } => {
                self.show_toast(format!("Saved {} {name}", res.kind), cx);
                if same_context {
                    self.load_list(res, cx);
                }
            }
            // SI6.
            EditTarget::Image {
                res,
                namespace,
                name,
                container,
                ..
            } => {
                self.show_toast(format!("Set image of {container} in {name}"), cx);
                if same_context {
                    self.load_list(res.clone(), cx);
                    // Rollout-watch RW1.
                    self.start_rollout(edit_context, res, namespace, name, cx);
                }
            }
            EditTarget::Key(r, key) => {
                // R6: values start masked again.
                if let Some(o) = self.store_open.as_mut().or(self.search_open.as_mut()) {
                    o.revealed.clear();
                }
                let what = key.unwrap_or_else(|| "new key".into());
                self.show_toast(format!("Saved {what} in {}", r.name), cx);
            }
            // M14.
            EditTarget::Action(Action::DeleteKey { r, key, .. }) => {
                if let Some(o) = self.store_open.as_mut().or(self.search_open.as_mut()) {
                    o.revealed.clear();
                }
                self.show_toast(format!("Deleted {key} from {}", r.name), cx);
            }
            EditTarget::Action(Action::Restart {
                res,
                namespace,
                name,
            }) => {
                self.show_toast(format!("Restarting {name}"), cx);
                if same_context {
                    self.load_list(res.clone(), cx);
                    // Rollout-watch RW1.
                    self.start_rollout(edit_context, res, namespace, name, cx);
                }
            }
            // Workload-actions WA8.
            EditTarget::Scale {
                res,
                namespace,
                name,
                watch,
                ..
            } => {
                self.show_toast(format!("Scaled {name} to {replicas}"), cx);
                if same_context {
                    self.load_list(res.clone(), cx);
                    if watch {
                        self.start_rollout(edit_context, res, namespace, name, cx);
                    }
                }
            }
            // Diagnose DG6.
            EditTarget::Action(Action::RollBack {
                namespace,
                name,
                to,
                ..
            }) => {
                self.show_toast(format!("Rolling {name} back to revision {}", to.number), cx);
                if same_context {
                    let res = ResType::deployments();
                    self.load_list(res.clone(), cx);
                    self.start_rollout(edit_context, res, namespace, name, cx);
                }
            }
            // Workload-actions WA3.
            EditTarget::Action(Action::Suspend { name, suspend, .. }) => {
                let done = if suspend { "Suspended" } else { "Resumed" };
                self.show_toast(format!("{done} {name}"), cx);
                if same_context {
                    self.load_list(ResType::cron_jobs(), cx);
                }
            }
            EditTarget::Action(Action::DeleteContext { .. } | Action::OpenShell { .. }) => {}
            EditTarget::Action(Action::RunNow { name, .. }) => {
                let job = created.unwrap_or_else(|| "a Job".into());
                self.show_toast(format!("Started {job} from {name}"), cx);
                if same_context {
                    self.load_list(ResType::cron_jobs(), cx);
                    self.load_list(ResType::jobs(), cx);
                }
            }
        }
        if same_context {
            self.refresh(cx);
        }
        cx.notify();
    }

    /// Every key of a ConfigMap or Secret, text or binary (M8a).
    fn key_names(&self, r: &ResourceRef) -> Vec<String> {
        let Some(snap) = self.snapshot() else {
            return Vec::new();
        };
        match r.kind {
            Kind::Secret => snap
                .secret(r)
                .map(|s| s.data.iter().map(|(k, _)| k.clone()).collect())
                .unwrap_or_default(),
            Kind::ConfigMap => snap
                .config_map(r)
                .map(|c| c.data.iter().map(|(k, _)| k.clone()).collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        }
    }

    // ---------- contexts (M10, M11) ----------

    /// M10: switches the app and makes it kubectl's current context.
    pub fn pick_context(&mut self, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.set_context(name.clone(), window, cx);
        if self.kubectl_context.as_deref() == Some(name.as_str()) {
            return;
        }
        cx.spawn(async move |this, cx| {
            let n = name.clone();
            let res = cx
                .background_executor()
                .spawn(async move { kh_kube::kubeconfig::use_context(&n) })
                .await;
            let _ = this.update(cx, |this, cx| match res {
                Ok(()) => {
                    this.kubectl_context = Some(name);
                    cx.notify();
                }
                Err(e) => this.show_warn_toast(format!("kubectl not switched: {}", e.message), cx),
            });
        })
        .detach();
    }

    /// M11: the × closes the picker and asks in the confirm dialog. The active context
    /// can't be deleted.
    pub fn ask_delete_context(
        &mut self,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.context.as_deref() == Some(name.as_str()) {
            return;
        }
        self.close_popover(window, cx);
        self.start_action(Action::DeleteContext { name }, window, cx);
    }

    /// M11: removes the context once confirmed.
    fn delete_context(&mut self, name: String, cx: &mut Context<Self>) {
        if self.context.as_deref() == Some(name.as_str()) {
            return;
        }
        cx.spawn(async move |this, cx| {
            let n = name.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    kh_kube::kubeconfig::delete_context(&n)?;
                    kh_kube::load_kubeconfig()
                })
                .await;
            let _ = this.update(cx, |this, cx| match res {
                Ok(configs) => {
                    this.states.remove(&name);
                    this.configs = Some(configs);
                    this.picker_index = 0;
                    this.show_toast(format!("Deleted context {name}"), cx);
                }
                Err(e) => this.show_warn_toast(format!("Not deleted: {}", e.message), cx),
            });
        })
        .detach();
        cx.notify();
    }

    // ---------- rendering ----------

    /// M4, M12, M13: Edit YAML (when `yaml`), Restart and Run now, right-aligned in a
    /// detail header. With the object's state (`obj`), also Scale and Suspend or Resume
    /// (workload-actions WA1, WA4). `None` when the kind has none.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn header_actions(
        &self,
        t: &Theme,
        res: &ResType,
        namespace: Option<String>,
        name: String,
        obj: Option<&RawObject>,
        yaml: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let mut buttons: Vec<AnyElement> = Vec::new();
        let ns = namespace.clone().unwrap_or_default();
        if *res == ResType::deployments() || *res == ResType::stateful_sets() {
            if let Some(obj) = obj {
                let on_delete = obj
                    .body
                    .pointer("/spec/updateStrategy/type")
                    .and_then(Value::as_str)
                    == Some("OnDelete");
                let target = EditTarget::Scale {
                    res: res.clone(),
                    namespace: ns.clone(),
                    name: name.clone(),
                    current: kh_core::manage::replicas(&obj.body),
                    watch: !on_delete,
                };
                buttons.push(
                    ui::icon_label_button(t, "scale", ui::Icon::Scale, "Scale")
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.start_scale(target.clone(), w, cx)
                        }))
                        .into_any_element(),
                );
            }
            let action = Action::Restart {
                res: res.clone(),
                namespace: ns.clone(),
                name: name.clone(),
            };
            buttons.push(
                ui::icon_label_button(t, "restart", ui::Icon::Restart, "Restart")
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.start_action(action.clone(), w, cx)),
                    )
                    .into_any_element(),
            );
        }
        if *res == ResType::cron_jobs() {
            if let Some(obj) = obj {
                let suspended = kh_core::manage::is_suspended(&obj.body);
                let action = Action::Suspend {
                    namespace: ns.clone(),
                    name: name.clone(),
                    suspend: !suspended,
                };
                let (icon, label) = if suspended {
                    (ui::Icon::Resume, "Resume")
                } else {
                    (ui::Icon::Pause, "Suspend")
                };
                buttons.push(
                    ui::icon_label_button(t, "suspend", icon, label)
                        .on_click(cx.listener(move |this, _, w, cx| {
                            this.start_action(action.clone(), w, cx)
                        }))
                        .into_any_element(),
                );
            }
            let action = Action::RunNow {
                namespace: ns,
                name: name.clone(),
            };
            buttons.push(
                ui::icon_label_button(t, "run-now", ui::Icon::Play, "Run now")
                    .on_click(
                        cx.listener(move |this, _, w, cx| this.start_action(action.clone(), w, cx)),
                    )
                    .into_any_element(),
            );
        }
        if yaml && res.yaml_editable() {
            let res = res.clone();
            buttons.push(
                ui::icon_label_button(t, "edit-yaml", ui::Icon::Pencil, "Edit YAML")
                    .on_click(cx.listener(move |this, _, w, cx| {
                        this.start_yaml_edit(res.clone(), namespace.clone(), name.clone(), w, cx)
                    }))
                    .into_any_element(),
            );
        }
        (!buttons.is_empty()).then(|| {
            div()
                .flex_1()
                .flex()
                .justify_end()
                .gap(px(6.))
                .children(buttons)
                .into_any_element()
        })
    }

    /// M2, M8: an inline key editor in a red frame, with its error and Save / Cancel.
    pub(crate) fn render_key_edit(
        &self,
        t: &Theme,
        session: &EditSession,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(editor) = session.editor.clone() else {
            return div().into_any_element();
        };
        // A few lines tall, growing up to the length that opens in the modal.
        let lines = editor
            .read(cx)
            .line_count()
            .clamp(3, kh_core::syntax::INLINE_LINES);
        let h = lines as f32 * 18. + 16.;
        div()
            .flex()
            .flex_col()
            // As wide as the pane, however long the lines: Save and the scrollbar stay
            // in view.
            .w_full()
            .min_w(px(0.))
            .gap(px(8.))
            .children(session.key_input.clone().map(|i| input_frame(t, i)))
            .child(self.editor_frame(t, editor, cx).h(px(h)))
            .child(self.edit_footer(t, session, cx))
            .into_any_element()
    }

    /// Set-image SI2: the image field in a red frame, with its error and Save / Cancel.
    pub(crate) fn render_image_edit(
        &self,
        t: &Theme,
        session: &EditSession,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(input) = session.key_input.clone() else {
            return div().into_any_element();
        };
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(input_frame(t, input))
            .child(self.edit_footer(t, session, cx))
            .into_any_element()
    }

    /// Error, key hints and Cancel / Save, under an editor.
    fn edit_footer(&self, t: &Theme, session: &EditSession, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .child(
                div().flex_1().min_w(px(0.)).children(
                    session
                        .error
                        .clone()
                        .map(|e| ui::warn_line(t, 12., e).text_color(t.danger)),
                ),
            )
            .child(div().text_size(px(11.)).text_color(t.faint).child(
                if session.editor.is_some() {
                    "⌘S save · Esc cancel"
                } else {
                    "↩ save · Esc cancel"
                },
            ))
            .when(session.editor.is_some() && !session.full, |d| {
                d.child(
                    ui::button(t, "edit-full", "Full size", ButtonKind::Secondary)
                        .on_click(cx.listener(|this, _, w, cx| this.expand_edit(w, cx))),
                )
            })
            .child(
                ui::button(t, "edit-cancel", "Cancel", ButtonKind::Secondary)
                    .on_click(cx.listener(|this, _, w, cx| this.cancel_edit(w, cx))),
            )
            .child(
                save_button(t, "edit-save", "Save", session.saving)
                    .on_click(cx.listener(|this, _, w, cx| this.request_save(w, cx))),
            )
            .into_any_element()
    }

    /// M4, M8: the full-size modal, for YAML or one key. A click outside doesn't close
    /// it, so edits aren't lost.
    pub(crate) fn render_edit_modal(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(session) = self.editing_full() else {
            return div().into_any_element();
        };
        let (badge, place, key) = match &session.target {
            EditTarget::Yaml {
                res,
                namespace,
                name,
            } => (
                ui::badge(res.kind.clone(), t.success, t.hover),
                match namespace {
                    Some(ns) => format!("{ns}/{name}"),
                    None => name.clone(),
                },
                None,
            ),
            EditTarget::Key(r, key) => (
                ui::kind_badge(t, r.kind),
                format!("{}/{}", r.namespace, r.name),
                Some(key.clone().unwrap_or_else(|| "New key".into())),
            ),
            _ => return div().into_any_element(),
        };
        let body: AnyElement = match (&session.editor, &session.load_error) {
            (Some(editor), _) => self
                .editor_frame(t, editor.clone(), cx)
                .flex_1()
                .into_any_element(),
            (None, Some(e)) => div()
                .flex_1()
                .p(px(20.))
                .child(ui::warn_line(t, 12., e.clone()))
                .into_any_element(),
            (None, None) => div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .text_color(t.muted)
                .child(ui::spinner("yaml-loading", 14., t.muted))
                .child("Loading…")
                .into_any_element(),
        };
        modal_layer(t, "edit-modal")
            .p(px(28.))
            .child(
                div()
                    .id("edit-modal-panel")
                    .occlude()
                    .flex()
                    .flex_col()
                    .size_full()
                    .gap(px(10.))
                    .p(px(16.))
                    .bg(t.raised)
                    .border_1()
                    .border_color(t.border_strong)
                    .rounded(px(10.))
                    .shadow_lg()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(badge)
                            .child(
                                div()
                                    .flex_shrink(1.)
                                    .min_w(px(0.))
                                    .truncate()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(place),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.))
                                    .truncate()
                                    .font_family(MONO)
                                    .text_size(px(12.))
                                    .children(key),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(t.muted)
                                    .child(session.context.clone()),
                            ),
                    )
                    // M8a: a new key's name.
                    .children(session.key_input.clone().map(|i| input_frame(t, i)))
                    .child(body)
                    .child(self.edit_footer(t, session, cx)),
            )
            .into_any_element()
    }

    /// M1: the confirm dialog. Names the context and target, never a secret value.
    pub(crate) fn render_confirm(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(session) = self.edit.as_ref().filter(|e| e.confirming()) else {
            return div().into_any_element();
        };
        let (mut title, mut button) = ("Save this change to the cluster?", "Save");
        let (action, target) = match (&session.target, &session.pending) {
            (EditTarget::Action(a), _) => {
                let (t, b, action, target) = a.describe();
                (title, button) = (t, b);
                (action, target)
            }
            (
                EditTarget::Yaml {
                    res,
                    namespace,
                    name,
                },
                _,
            ) => (
                format!("Replace {}", res.kind),
                match namespace {
                    Some(ns) => format!("{ns}/{name}"),
                    None => name.clone(),
                },
            ),
            (
                EditTarget::Image {
                    res,
                    namespace,
                    name,
                    container,
                    ..
                },
                Some(Pending::Image(_)),
            ) => {
                (title, button) = ("Change this image?", "Set image");
                (
                    format!("Set image of container {container} in {}", res.kind),
                    format!("{namespace}/{name}"),
                )
            }
            (
                EditTarget::Scale {
                    res,
                    namespace,
                    name,
                    ..
                },
                _,
            ) => {
                (title, button) = if res.kind == "StatefulSet" {
                    ("Scale this StatefulSet?", "Scale")
                } else {
                    ("Scale this Deployment?", "Scale")
                };
                (
                    format!("Change the replicas of {}", res.kind),
                    format!("{namespace}/{name}"),
                )
            }
            (EditTarget::Key(r, existing), Some(Pending::Key { key, .. })) => (
                if existing.is_some() {
                    format!("Change key {key} in {}", r.kind.label())
                } else {
                    format!("Add key {key} to {}", r.kind.label())
                },
                format!("{}/{}", r.namespace, r.name),
            ),
            _ => return div().into_any_element(),
        };
        let row = |label: &'static str, value: String| {
            div()
                .flex()
                .gap(px(12.))
                .child(div().w(px(70.)).text_color(t.muted).child(label))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.))
                        .font_family(MONO)
                        .text_size(px(12.))
                        .child(value),
                )
        };
        modal_layer(t, "confirm-layer")
            .items_center()
            .justify_center()
            .child(
                div()
                    .id("confirm-dialog")
                    .occlude()
                    .w(px(440.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .p(px(18.))
                    .bg(t.raised)
                    .border_1()
                    .border_color(t.border_strong)
                    .rounded(px(10.))
                    .shadow_lg()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(14.))
                            .child(title),
                    )
                    .child(row("Action", action))
                    // M11: the object is the context itself.
                    .map(|d| match &session.target {
                        EditTarget::Action(Action::DeleteContext { .. }) => {
                            d.child(row("Context", target))
                        }
                        _ => d
                            .child(row("Object", target))
                            .child(row("Context", session.context.clone())),
                    })
                    // SI4: both images.
                    .map(|d| match (&session.target, &session.pending) {
                        (EditTarget::Image { current, .. }, Some(Pending::Image(image))) => d
                            .child(row("New", image.clone()))
                            .child(row("Current", current.clone())),
                        // Diagnose DG4.
                        (EditTarget::Action(Action::RollBack { to, from, .. }), _) => d
                            .child(row("New", to.images.clone()))
                            .child(row("Current", from.images.clone())),
                        _ => d,
                    })
                    // Workload-actions WA4, WA6.
                    .map(|d| match (&session.target, &session.key_input) {
                        (EditTarget::Scale { res, current, .. }, Some(input)) => {
                            let zero = input.read(cx).text().trim().parse() == Ok(0);
                            d.child(row("Current", current.to_string()))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(12.))
                                        .child(
                                            div()
                                                .w(px(70.))
                                                .text_color(t.muted)
                                                .child("Replicas"),
                                        )
                                        .child(input_frame(t, input.clone()).w(px(110.)))
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(t.faint)
                                                .child("↑↓ change · ↩ scale · Esc cancel"),
                                        ),
                                )
                                .when(zero, |d| {
                                    d.child(ui::warn_line(
                                        t,
                                        12.,
                                        format!("0 stops every pod of this {}.", res.kind),
                                    ))
                                })
                                .children(session.autoscaler.as_ref().map(|hpa| {
                                    ui::warn_line(
                                        t,
                                        12.,
                                        format!(
                                            "HorizontalPodAutoscaler {hpa} also sets the replicas and can change them again."
                                        ),
                                    )
                                }))
                        }
                        _ => d,
                    })
                    .children(
                        session
                            .error
                            .clone()
                            .map(|e| ui::warn_line(t, 12., e).text_color(t.danger)),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.))
                            .pt(px(4.))
                            .child(
                                ui::button(t, "confirm-cancel", "Cancel", ButtonKind::Secondary)
                                    .on_click(
                                        cx.listener(|this, _, w, cx| this.cancel_confirm(w, cx)),
                                    ),
                            )
                            .child(
                                save_button(t, "confirm-save", button, session.saving).on_click(
                                    cx.listener(|this, _, w, cx| this.confirm_save(w, cx)),
                                ),
                            ),
                    ),
            )
            .into_any_element()
    }
}

/// Save and Cancel in the editor.
fn editor_sub(
    editor: &Entity<Editor>,
    window: &mut Window,
    cx: &mut Context<KubeHuman>,
) -> Subscription {
    cx.subscribe_in(
        editor,
        window,
        |this, _, ev: &EditorEvent, w, cx| match ev {
            EditorEvent::Save => this.request_save(w, cx),
            EditorEvent::Cancel => this.cancel_edit(w, cx),
        },
    )
}

impl KubeHuman {
    /// M2: the editor in a red frame, with scrollbars.
    fn editor_frame(&self, t: &Theme, editor: Entity<Editor>, cx: &mut Context<Self>) -> gpui::Div {
        let handle = editor.read(cx).scroll_handle();
        let id = format!("sb-editor-{}", editor.entity_id());
        let frame = editor_frame(t, self.scrollbars(t, id, &handle, editor, cx));
        // The wheel scrolls the editor, which has already moved by now. The pane around
        // it scrolls only once the editor is past its first or last line.
        frame.on_scroll(move |_, _, cx| {
            let (y, max) = (handle.offset().y, handle.max_offset().y);
            if max > px(0.) && y <= px(0.) && y >= -max {
                cx.stop_propagation();
            }
        })
    }
}

/// M2: a single-line field in a red frame.
fn input_frame(t: &Theme, input: Entity<TextInput>) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .h(px(30.))
        .px(px(8.))
        .rounded(px(6.))
        .border_2()
        .border_color(t.danger)
        .bg(t.surface)
        .font_family(MONO)
        .text_size(px(12.))
        .child(input)
}

fn editor_frame(t: &Theme, editor: impl IntoElement) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .min_h(px(0.))
        .rounded(px(6.))
        .border_2()
        .border_color(t.danger)
        .bg(t.surface)
        .overflow_hidden()
        .font_family(MONO)
        .text_size(px(12.))
        .line_height(px(18.))
        .child(editor)
}

fn save_button(
    t: &Theme,
    id: &'static str,
    label: &'static str,
    saving: bool,
) -> gpui::Stateful<gpui::Div> {
    ui::button(
        t,
        id,
        match (saving, label) {
            (false, l) => l,
            (true, "Save") => "Saving…",
            (true, _) => "Working…",
        },
        ButtonKind::Primary,
    )
    .bg(t.danger)
    .border_color(t.danger)
    .when(saving, |d| d.opacity(0.6))
}

/// A full-window layer that dims the app and swallows clicks outside its content.
fn modal_layer(t: &Theme, id: &'static str) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .absolute()
        .inset_0()
        .flex()
        .flex_col()
        .occlude()
        .bg(gpui::black().opacity(if t.dark { 0.45 } else { 0.18 }))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}
