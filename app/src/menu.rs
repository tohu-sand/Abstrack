//! The window's menu bar, and the menus a right click shows. Every item does
//! something; items arrive with the features behind them. Items that act on
//! the view are passed to the window.

pub const OPEN: &str = "file.open";
pub const SAVE: &str = "file.save";
pub const SAVE_AS: &str = "file.saveAs";
pub const CLOSE: &str = "file.close";
pub const QUIT: &str = "file.quit";
pub const RECENT_PREFIX: &str = "file.recent.";
pub const UNDO: &str = "edit.undo";
pub const REDO: &str = "edit.redo";
pub const ABOUT: &str = "help.about";

/// Menu ids handled by the window, not by the document side. Saving and undoing go
/// through the window so that a comment being typed is finished first, and
/// Ctrl+Z in a text field undoes the typing.
pub const WINDOW_COMMANDS: &[&str] = &[
    SAVE,
    SAVE_AS,
    UNDO,
    REDO,
    "comment.highlight",
    "comment.replace",
    "comment.strikeOut",
    "comment.underline",
    "comment.insert",
    "comment.note",
    "comment.area",
    "comment.edit",
    "comment.reply",
    "comment.delete",
    "comment.check",
    "comment.copyEditText",
    "comment.copyUnchecked",
    "edit.copy",
    "edit.find",
    "edit.findNext",
    "edit.findPrevious",
    "edit.author",
    "edit.colors",
    "view.list",
    "view.fitWidth",
    "view.fitPage",
    "view.actualSize",
    "view.zoomIn",
    "view.zoomOut",
    "view.listLarger",
    "view.listSmaller",
    "view.searchList",
    "view.filterList",
    "go.nextPage",
    "go.previousPage",
    "go.firstPage",
    "go.lastPage",
    "go.page",
    "go.nextUnchecked",
    "go.previousUnchecked",
    "go.outline",
    "help.shortcuts",
];

/// The keys of the menu's items, shown beside them and matched by the window.
pub const SHORTCUTS: &[(&str, &str)] = &[
    (OPEN, "CmdOrCtrl+O"),
    (SAVE, "CmdOrCtrl+S"),
    (SAVE_AS, "CmdOrCtrl+Shift+S"),
    (CLOSE, "CmdOrCtrl+W"),
    (UNDO, "CmdOrCtrl+Z"),
    (REDO, "CmdOrCtrl+Shift+Z"),
    ("edit.copy", "CmdOrCtrl+C"),
    ("edit.find", "CmdOrCtrl+F"),
    ("edit.findNext", "F3"),
    ("edit.findPrevious", "Shift+F3"),
    ("view.list", "F4"),
    ("view.fitWidth", "CmdOrCtrl+2"),
    ("view.fitPage", "CmdOrCtrl+0"),
    ("view.actualSize", "CmdOrCtrl+1"),
    ("view.zoomIn", "CmdOrCtrl+Shift+Equal"),
    ("view.zoomOut", "CmdOrCtrl+Shift+Minus"),
    ("view.listLarger", "CmdOrCtrl+Equal"),
    ("view.listSmaller", "CmdOrCtrl+Minus"),
    ("view.searchList", "CmdOrCtrl+Shift+F"),
    ("go.nextPage", "CmdOrCtrl+PageDown"),
    ("go.previousPage", "CmdOrCtrl+PageUp"),
    ("go.firstPage", "CmdOrCtrl+Home"),
    ("go.lastPage", "CmdOrCtrl+End"),
    ("go.page", "CmdOrCtrl+G"),
    ("go.nextUnchecked", "F8"),
    ("go.previousUnchecked", "Shift+F8"),
    ("go.outline", "CmdOrCtrl+B"),
    ("help.shortcuts", "F1"),
];

fn shortcut(id: &str) -> Option<&'static str> {
    SHORTCUTS.iter().find(|(item, _)| *item == id).map(|(_, keys)| *keys)
}


#[derive(Clone, PartialEq)]
pub struct MenuState {
    pub recent: Vec<String>,
    pub list_visible: bool,
    pub has_document: bool,
    /// A document is open and not for viewing only.
    pub editable: bool,
    pub dirty: bool,
    /// What undo and redo would act on.
    pub undo: Option<String>,
    pub redo: Option<String>,
}

impl MenuState {
    fn undo_label(&self) -> String {
        match &self.undo {
            Some(what) => format!("元に戻す(&U): {what}"),
            None => "元に戻す(&U)".to_string(),
        }
    }

    fn redo_label(&self) -> String {
        match &self.redo {
            Some(what) => format!("やり直し(&R): {what}"),
            None => "やり直し(&R)".to_string(),
        }
    }
}

/// An entry of a menu, as the system's menu is made from it.
#[derive(Clone, PartialEq, Debug)]
pub enum Entry {
    Item {
        id: String,
        /// With `&` before the access key; keys shown beside it follow a tab.
        label: String,
        enabled: bool,
        /// `Some` for an item that shows a check mark when on.
        checked: Option<bool>,
    },
    Submenu { label: String, enabled: bool, entries: Vec<Entry> },
    Separator,
}

fn item(id: &str, label: &str, enabled: bool) -> Entry {
    let label = match shortcut(id) {
        Some(keys) => format!("{label}\t{}", shown_keys(keys)),
        None => label.to_string(),
    };
    Entry::Item { id: id.to_string(), label, enabled, checked: None }
}

fn submenu(label: &str, enabled: bool, entries: Vec<Entry>) -> Entry {
    Entry::Submenu { label: label.to_string(), enabled, entries }
}

/// "CmdOrCtrl+Shift+Equal" as the menu shows it: "Ctrl+Shift++".
fn shown_keys(keys: &str) -> String {
    keys.split('+')
        .map(|part| match part {
            "CmdOrCtrl" if cfg!(target_os = "macos") => "Cmd",
            "CmdOrCtrl" => "Ctrl",
            "Equal" => "+",
            "Minus" => "-",
            other => other,
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// The menu bar for `state`.
pub fn bar(state: &MenuState) -> Vec<Entry> {
    let doc = state.has_document;
    let editable = state.editable;

    let recent = state
        .recent
        .iter()
        .enumerate()
        .map(|(i, path)| Entry::Item {
            id: format!("{RECENT_PREFIX}{i}"),
            label: format!("&{} {}", (i + 1) % 10, path.replace('&', "&&")),
            enabled: true,
            checked: None,
        })
        .collect();
    let file = submenu(
        "ファイル(&F)",
        true,
        vec![
            item(OPEN, "開く(&O)...", true),
            submenu("最近使ったファイル(&R)", !state.recent.is_empty(), recent),
            Entry::Separator,
            item(SAVE, "上書き保存(&S)", editable && state.dirty),
            item(SAVE_AS, "名前を付けて保存(&A)...", editable),
            Entry::Separator,
            item(CLOSE, "閉じる(&C)", doc),
            Entry::Separator,
            item(QUIT, "終了(&X)", true),
        ],
    );
    // Single keys are shown but are not among `SHORTCUTS`: the window acts
    // on them only while no text field has the keyboard.
    let comment = submenu(
        "コメントを入れる(&M)",
        editable,
        vec![
            item("comment.highlight", "ハイライト(&H)\tH", editable),
            item("comment.replace", "置換(&R)\tR", editable),
            item("comment.strikeOut", "取り消し線(&D)\tD", editable),
            item("comment.underline", "下線(&U)\tU", editable),
            item("comment.insert", "挿入(&I)\tI", editable),
            item("comment.note", "メモ(&N)\tN", editable),
            item("comment.area", "長方形(&A)\tEnter", editable),
        ],
    );
    let edit = submenu(
        "編集(&E)",
        true,
        vec![
            item(UNDO, &state.undo_label(), editable && state.undo.is_some()),
            item(REDO, &state.redo_label(), editable && state.redo.is_some()),
            Entry::Separator,
            item("edit.copy", "コピー(&C)", true),
            Entry::Separator,
            comment,
            item("comment.edit", "コメントを編集(&E)\tEnter", editable),
            item("comment.reply", "返信(&Y)", editable),
            item("comment.delete", "コメントを削除(&L)\tDelete", editable),
            item("comment.check", "チェックを付ける・外す(&K)\tSpace", editable),
            Entry::Separator,
            item("comment.copyEditText", "置換後の文字列をコピー(&T)", doc),
            item("comment.copyUnchecked", "未対応の一覧をコピー(&O)", doc),
            Entry::Separator,
            item("edit.find", "検索(&F)...", doc),
            item("edit.findNext", "次を検索(&N)", doc),
            item("edit.findPrevious", "前を検索(&P)", doc),
            Entry::Separator,
            item("edit.author", "コメントの作成者名(&A)...", true),
            item("edit.colors", "コメントの色(&I)...", true),
        ],
    );
    let list = match item("view.list", "コメント一覧(&L)", true) {
        Entry::Item { id, label, enabled, .. } => Entry::Item { id, label, enabled, checked: Some(state.list_visible) },
        other => other,
    };
    let view = submenu(
        "表示(&V)",
        true,
        vec![
            list,
            Entry::Separator,
            item("view.fitWidth", "幅に合わせる(&W)", doc),
            item("view.fitPage", "ページ全体(&P)", doc),
            item("view.actualSize", "実際のサイズ(&A)", doc),
            item("view.zoomIn", "拡大(&I)", doc),
            item("view.zoomOut", "縮小(&O)", doc),
            Entry::Separator,
            item("view.listLarger", "一覧の文字を大きく(&G)", true),
            item("view.listSmaller", "一覧の文字を小さく(&S)", true),
            Entry::Separator,
            item("view.searchList", "コメントを検索(&F)...", doc),
            item("view.filterList", "コメントを絞り込む(&R)...", doc),
        ],
    );
    let go = submenu(
        "移動(&G)",
        true,
        vec![
            item("go.nextPage", "次のページ(&N)", doc),
            item("go.previousPage", "前のページ(&P)", doc),
            item("go.firstPage", "最初のページ(&F)", doc),
            item("go.lastPage", "最後のページ(&L)", doc),
            item("go.page", "ページを指定(&G)...", doc),
            Entry::Separator,
            item("go.nextUnchecked", "次の未対応へ(&U)", doc),
            item("go.previousUnchecked", "前の未対応へ(&D)", doc),
            Entry::Separator,
            item("go.outline", "しおり(&B)...", doc),
        ],
    );
    let help = submenu(
        "ヘルプ(&H)",
        true,
        vec![item("help.shortcuts", "ショートカット一覧(&K)", true), Entry::Separator, item(ABOUT, "バージョン情報(&A)", true)],
    );
    vec![file, edit, view, go, help]
}

/// The item `id` of `entries` or of their submenus, when it can be chosen.
pub fn is_enabled(entries: &[Entry], id: &str) -> bool {
    entries.iter().any(|entry| match entry {
        Entry::Item { id: item, enabled, .. } => item == id && *enabled,
        Entry::Submenu { enabled, entries, .. } => *enabled && is_enabled(entries, id),
        Entry::Separator => false,
    })
}

/// The menu of a right click: `(id, text)` pairs naming commands of the menu
/// bar, so that a choice is handled as the menu bar's is. An empty id draws
/// a line.
pub fn context(entries: &[(String, String)]) -> Vec<Entry> {
    entries
        .iter()
        .map(|(id, text)| match id.is_empty() {
            true => Entry::Separator,
            false => Entry::Item { id: id.clone(), label: text.clone(), enabled: true, checked: None },
        })
        .collect()
}
