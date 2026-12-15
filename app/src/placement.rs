//! Remembering where the window was.

use serde::{Deserialize, Serialize};

/// Where the window's outer corner is and how large it is inside its frame
/// and menu bar, in physical pixels.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Placement {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}
