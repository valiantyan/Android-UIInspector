pub mod platform;
pub mod state;
pub mod views;

use gpui::Global;
use inspector_adb::InspectorSession;
use std::sync::Arc;

#[derive(Default)]
pub struct ActiveSessionGlobal(pub Option<Arc<InspectorSession>>);

impl Global for ActiveSessionGlobal {}
