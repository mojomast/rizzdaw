//! Compare gestures are scoped to the rendered editor, applied document and
//! draft revision. DraftCompare alone owns the patch and inspection phase.
use super::{Dock, Editor, Studio, compare_begin, compare_restore};
use rune::{El, Tx, row};

pub(super) struct Session {
    identity: u64,
    #[cfg(feature = "workspace-experimental")]
    ui: crate::workspace_ui::compare::CompareUi,
}

impl Default for Session {
    fn default() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            identity: NEXT.fetch_add(1, Ordering::Relaxed),
            #[cfg(feature = "workspace-experimental")]
            ui: Default::default(),
        }
    }
}

pub(super) fn key(e: &Editor) -> String {
    format!(
        "forge-ab-{}-{}-{}-{}",
        e.comparison.identity,
        e.source_revision,
        e.draft.edit_revision(),
        e.compare.compare_revision()
    )
}

pub(super) fn bind(e: &Editor, dock: &Dock, face: El, restore: bool) -> El {
    let control = if restore {
        "forge-compare-restore"
    } else {
        "forge-compare"
    };
    let binding = key(e);
    let scope = binding.clone();
    let revision = e.draft.edit_revision();
    let button = dock.button(face, control, move |s, tx| {
        activate(s, tx, &scope, revision, restore);
    });
    // A keyed parent also retires an already held pointer when Rune rebuilds
    // a same-name button for another draft. Keep the inner focus key stable.
    row().key(binding).child(button)
}

pub(super) fn activate(s: &mut Studio, tx: &mut Tx, scope: &str, revision: u64, restore: bool) {
    let Some(e) = s.forge.editor.as_ref() else {
        return;
    };
    let target = e.draft.target();
    let compare_revision = e.compare.compare_revision();
    if !e.current(s)
        || e.submitted
        || (!restore && (!e.writable(s, target) || super::super::control_edit_active(s)))
    {
        return;
    }
    #[cfg(feature = "workspace-experimental")]
    {
        use crate::workspace_ui::compare::{
            CompareAction, CompareHost, CompareIntent, CompareModel, CompareUi, reduce,
        };
        struct Host<'a> {
            model: CompareModel,
            ui: &'a mut CompareUi,
        }
        impl CompareHost for Host<'_> {
            fn compare_ui(&self) -> &CompareUi {
                self.ui
            }
            fn compare_ui_mut(&mut self) -> &mut CompareUi {
                self.ui
            }
            fn compare_model(&self, name: &str) -> Option<&CompareModel> {
                (self.model.key == name).then_some(&self.model)
            }
            fn emit_compare(&mut self, _: CompareIntent) {
                unreachable!("reducer returns the intent")
            }
        }
        let model = CompareModel {
            key: key(e),
            unavailable_reason: (!e.draft.dirty()).then(|| "No draft changes".into()),
            active: e.compare.comparing(),
            revision: e.draft.edit_revision(),
        };
        let compare = scope.to_owned();
        let action = if restore {
            CompareAction::Restore { compare, revision }
        } else {
            CompareAction::Begin { compare, revision }
        };
        let Some(e) = s.forge.editor.as_mut() else {
            return;
        };
        let mut host = Host {
            model,
            ui: &mut e.comparison.ui,
        };
        match reduce(&mut host, action).as_slice() {
            [CompareIntent::BeginCompare { .. }] => compare_begin(s, target, tx),
            [CompareIntent::RestoreOriginal { .. }] => compare_restore(s, target, tx),
            _ => {}
        }
    }
    #[cfg(not(feature = "workspace-experimental"))]
    if key(e) == scope && revision == e.draft.edit_revision() && restore == e.compare.comparing() {
        if restore {
            compare_restore(s, target, tx);
        } else {
            compare_begin(s, target, tx);
        }
    }
    // Loaded A has no Explore selection to retire. Stop the previous loop
    // and clear its failure as soon as the VM accepts either transition.
    if let Some(e) = &mut s.forge.editor
        && e.compare.compare_revision() != compare_revision
    {
        e.audition.replace_preview();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Controller, Score, forge};
    use rune::{Cx, Env, Runtime};
    use std::sync::Arc;

    fn manual_session() -> anyhow::Result<(rizzdaw_cli::Staging, Studio)> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = Controller::create(&dir.path().join("Compare.rizz"))?;
        let mut song = Score::load(&path, true)?;
        song.ctl.add_forge_track("Gold Finch")?;
        song.reindex();
        let mut s = Studio::new(song);
        forge::open_first_editor_filter1(&mut s);
        let e = s.forge.editor.as_mut().unwrap();
        e.audition.use_manual_worker();
        e.audition.set_elapsed_ms(350);
        e.draft
            .set("filter1.cutoff", serde_json::json!(0.83))
            .unwrap();
        Ok((dir, s))
    }

    #[test]
    fn idle_preview_redraws_once_for_completion_status_clear_and_terminal_error()
    -> anyhow::Result<()> {
        let (_dir, mut s) = manual_session()?;
        let poll = |s: &mut Studio| forge::poll_audition_redraw(s, &mut Tx::default(), None);
        assert!(!poll(&mut s), "enqueue only");
        let e = s.forge.editor.as_mut().unwrap();
        let (old, _) = e.audition.take_job();
        e.audition.replace_preview();
        e.audition.complete_job(old, Err("superseded"));
        assert!(!poll(&mut s), "stale completion and new enqueue");
        assert!(!poll(&mut s), "still waiting");

        let e = s.forge.editor.as_ref().unwrap();
        let (fresh, _) = e.audition.take_job();
        e.audition.complete_job(fresh, Ok(()));
        assert!(poll(&mut s), "silent success");
        assert!(!poll(&mut s));

        let e = s.forge.editor.as_mut().unwrap();
        e.draft
            .set("filter1.cutoff", serde_json::json!(0.76))
            .unwrap();
        assert!(!poll(&mut s));
        let e = s.forge.editor.as_ref().unwrap();
        let (failed, _) = e.audition.take_job();
        e.audition.complete_job(failed, Err("patch rejected"));
        assert!(poll(&mut s));
        assert!(!poll(&mut s));
        let e = s.forge.editor.as_mut().unwrap();
        assert_eq!(e.audition.status(), Some("patch rejected"));
        e.draft
            .set("filter1.cutoff", serde_json::json!(0.69))
            .unwrap();
        assert!(poll(&mut s), "clear the old error while rendering");
        assert!(!poll(&mut s));

        let e = s.forge.editor.as_ref().unwrap();
        assert_eq!(e.audition.status(), None);
        let (last, _) = e.audition.take_job();
        e.audition
            .complete_job(last, Err("Forge audition score is silent"));
        assert!(poll(&mut s), "terminal failure has no pending wake");
        assert!(!poll(&mut s), "terminal state must stay idle");
        let e = s.forge.editor.as_ref().unwrap();
        assert_eq!(e.audition.status(), Some("Forge audition score is silent"));
        assert_eq!(e.audition.in_flight, 0);
        assert!(!e.audition.output_requested());
        Ok(())
    }

    fn poll_preview(rt: &mut Runtime<Studio>) -> &Editor {
        rt.frame(0.032);
        rt.state.forge.editor.as_ref().unwrap()
    }

    #[test]
    fn loaded_compare_stops_draft_loop_and_restore_clears_failed_preview() -> anyhow::Result<()> {
        let (_dir, s) = manual_session()?;
        let doc = s.song.doc().clone();
        let request = s.forge.editor.as_ref().unwrap().draft.request().unwrap();
        let mut rt = Runtime::new(
            s,
            |s: &Studio, _: &mut Cx<Studio>| forge::view(s, 960., 640.),
            (960., 640.),
            Env::new(true, 1.),
        );
        // No Runtime::update to force a rebuild: the poll must publish the
        // worker result. Only the manual worker sees simulated output permission.
        rt.poll = Some(|s, _, tx| {
            let mut info = s.song.ctl.telemetry();
            info.null_audio = false;
            s.null = false;
            s.null_explicit = false;
            forge::poll_audition_redraw(s, tx, Some(&info))
        });
        rt.frame(0.);
        let e = poll_preview(&mut rt);
        let (first, draft) = e.audition.take_job();
        e.audition.complete_job(first, Ok(()));
        assert!(poll_preview(&mut rt).audition.output_requested());

        // Go directly to A, without an intermediate XY selection.
        rt.click("forge-compare");
        rt.frame(0.016);
        assert!(
            !rt.state
                .forge
                .editor
                .as_ref()
                .unwrap()
                .audition
                .output_requested()
        );
        let e = poll_preview(&mut rt);
        let (loaded, patch) = e.audition.take_job();
        assert_ne!(patch, draft);
        e.audition
            .complete_job(loaded, Err("loaded render rejected"));
        let e = poll_preview(&mut rt);
        assert!(!e.audition.output_requested());
        assert_eq!(e.audition.status(), Some("loaded render rejected"));
        let visible = |rt: &Runtime<Studio>, label: &str| {
            rt.elements()
                .iter()
                .any(|el| !el.exiting && el.text.as_deref() == Some(label))
        };
        assert!(visible(&rt, "Apply saves the draft · audition silent"));

        rt.click("forge-compare-restore");
        rt.frame(0.016);
        assert!(visible(&rt, "Draft · Apply to hear"));
        let e = poll_preview(&mut rt);
        assert_eq!(e.audition.status(), None);
        assert_eq!(e.draft.request(), Some(request));
        let (retry, restored) = e.audition.take_job();
        assert_eq!(restored, draft);
        e.audition.complete_job(retry, Ok(()));
        assert!(poll_preview(&mut rt).audition.output_requested());
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        Ok(())
    }
}
