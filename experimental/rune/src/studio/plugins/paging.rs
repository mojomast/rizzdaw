//! The page's first parameter follows its ID, even if an external editor
//! changes the visible order. No duplicate permanent parameter cache.
use super::GenericParam;
use crate::workspace_ui::param_list::{
    ParamListAction, ParamListHost, ParamListIntent, ParamListModel, ParamListUi, ParamRow, reduce,
};

struct Cursor {
    list: ParamListModel,
    ui: ParamListUi,
}

impl ParamListHost for Cursor {
    fn param_list_ui(&self) -> &ParamListUi {
        &self.ui
    }
    fn param_list_ui_mut(&mut self) -> &mut ParamListUi {
        &mut self.ui
    }
    fn param_list_model(&self, key: &str) -> Option<&ParamListModel> {
        (key == self.list.key).then_some(&self.list)
    }
    fn emit_param_list(&mut self, _: ParamListIntent) {
        // Paging does not dispatch edits. Values go through Gesture::commit.
    }
}

pub(super) fn navigate<'a>(
    rows: impl Iterator<Item = &'a GenericParam>,
    anchor: Option<u32>,
    delta: i32,
) -> usize {
    let Some(id) = anchor else {
        return 0;
    };
    let rows = rows
        .map(|p| ParamRow {
            param_id: p.info.id.to_string(),
            label: p.info.name.clone(),
            value_text: p.value_text.clone().unwrap_or_default(),
            unavailable_reason: (!p.is_editable()).then(|| "Read only".into()),
        })
        .collect();
    let mut cursor = Cursor {
        list: ParamListModel {
            key: "inspector".into(),
            rows,
            revision: 0,
        },
        ui: ParamListUi::default(),
    };
    cursor.ui.focus.row_id = Some(id.to_string());
    let list = cursor.list.key.clone();
    let _ = reduce(
        &mut cursor,
        ParamListAction::Reanchor { list: list.clone() },
    );
    if delta != 0 && cursor.ui.focus.cursor.is_some() {
        let _ = reduce(
            &mut cursor,
            ParamListAction::Page {
                list,
                dir: delta,
                revision: 0,
            },
        );
    }
    cursor.ui.focus.cursor.unwrap_or(0)
}

#[cfg(test)]
#[test]
fn page_tracks_param_id_across_reorder_and_retires_an_ambiguous_bank() {
    let row = |id| GenericParam {
        info: rizz_core::plugin_api::PluginParamInfo {
            id,
            name: "Gain".into(),
            module: String::new(),
            min: 0.,
            max: 1.,
            default: 0.,
            is_stepped: false,
            is_hidden: false,
            is_read_only: false,
        },
        value: Some(0.),
        value_text: None,
        normalized: Some(0.),
    };
    let mut rows: Vec<_> = (0..15).map(row).collect();
    assert_eq!(navigate(rows.iter(), Some(0), 7), 7);
    rows.swap(7, 12);
    assert_eq!(navigate(rows.iter(), Some(7), 0), 12);
    assert_eq!(navigate(rows.iter(), Some(7), -7), 5);
    rows.remove(12);
    assert_eq!(navigate(rows.iter(), Some(7), 0), 0);
    let mut duplicate = row(1);
    duplicate.info.is_hidden = true;
    rows.push(duplicate);
    let mut inspector = super::Inspector::default();
    assert!(inspector.refresh(
        Some(super::tests::target()),
        std::time::Instant::now(),
        |_| Ok(rows)
    ));
    assert!(inspector.rows.is_empty());
    assert!(inspector.error.unwrap().contains("Duplicate"));
}
