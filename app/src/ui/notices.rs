//! What the status bar asks about until it is answered: the open file changed
//! or taken away by another program, and changes that a run which ended
//! abruptly did not save.

use super::workspace::Workspace;
use crate::document::DocumentInfo;
use crate::host::AppHandle;
use crate::recovery::{Offer, Recovery};
use crate::watch::Outside;
use gpui::Context;

#[derive(Clone, Copy, PartialEq)]
pub enum Answer {
    Reload,
    Restore,
    Discard,
}

pub struct Notice {
    pub text: String,
    /// The buttons, each with what its tooltip adds to the notice and the label.
    pub actions: Vec<(&'static str, Option<String>, Answer)>,
}

#[derive(Default)]
pub struct Notices {
    pub outside: Outside,
    offers: Vec<Offer>,
    /// The page to come back to after reading the file again.
    return_to: Option<(String, usize)>,
}

impl Notices {
    pub fn load_offers(&mut self, app: &AppHandle) {
        self.offers = app.state::<Recovery>().offers();
    }

    /// A document was opened (or none is): the page to show first.
    pub fn opened(&mut self, doc: Option<&DocumentInfo>) -> usize {
        self.outside = doc.map(|d| d.outside).unwrap_or_default();
        match (self.return_to.take(), doc) {
            (Some((path, page)), Some(doc)) if path == doc.path => page.min(doc.pages.len().saturating_sub(1)),
            _ => 0,
        }
    }

    pub fn current(&self, doc: Option<&DocumentInfo>) -> Option<Notice> {
        if let Some(doc) = doc {
            match self.outside {
                Outside::Changed => {
                    return Some(Notice {
                        text: format!("{} が別のアプリで変更されました。", doc.file_name),
                        actions: vec![("再読み込み", None, Answer::Reload)],
                    });
                }
                Outside::Missing => {
                    return Some(Notice {
                        text: format!("{} が元の場所にありません。保存するときは「名前を付けて保存」を使ってください。", doc.file_name),
                        actions: Vec::new(),
                    });
                }
                Outside::Same => {}
            }
        }
        let offer = self.offers.first()?;
        Some(Notice {
            text: format!("{}、{} の変更が保存されずに終わりました", offer.written, offer.file_name),
            actions: vec![("復元", Some(offer.path.clone()), Answer::Restore), ("破棄", None, Answer::Discard)],
        })
    }
}

impl Workspace {
    pub(super) fn answer_notice(&mut self, answer: Answer, _: &mut Context<Self>) {
        let offer = self.notices.offers.first().map(|o| o.id.clone());
        match (answer, offer) {
            (Answer::Reload, _) => {
                if let Some(doc) = &self.doc {
                    self.notices.return_to = Some((doc.path.clone(), self.current_page));
                    crate::open::reload(&self.app);
                }
            }
            (Answer::Restore, Some(id)) => crate::api::restore_recovery(&self.app, id),
            (Answer::Discard, Some(id)) => crate::restore::ask_discard(&self.app, id),
            _ => {}
        }
    }
}
