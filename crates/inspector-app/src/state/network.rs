use super::{InspectorApp, StatusLevel};
use crate::views::network_window::NetworkWindowView;
use gpui::{
    AppContext as _, Bounds, Context, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowOptions, point, px, size,
};
use gpui_component::Root;
use inspector_adb::ConnectionMode;
use inspector_protocol::NetworkRecord;
use std::sync::Arc;

pub const MAX_NETWORK_RECORDS: usize = 500;
pub const MAX_NETWORK_TOTAL_BODY_BYTES: usize = 32 * 1024 * 1024;

const NET_WINDOW_WIDTH: f32 = 980.0;
const NET_WINDOW_HEIGHT: f32 = 700.0;
const NET_WINDOW_MIN_WIDTH: f32 = 640.0;
const NET_WINDOW_MIN_HEIGHT: f32 = 440.0;

fn record_body_bytes(record: &NetworkRecord) -> usize {
    record.request_body.as_ref().map_or(0, String::len)
        + record.response_body.as_ref().map_or(0, String::len)
}

impl InspectorApp {
    pub fn reset_network_state(&mut self) {
        self.network_records.clear();
        self.network_total_body_bytes = 0;
        self.network_capturing = true;
        self.network_version = self.network_version.wrapping_add(1);
    }

    pub fn upsert_network_record(&mut self, record: NetworkRecord) {
        let new_cost = record_body_bytes(&record);
        let arc_record = Arc::new(record);
        if let Some(existing) = self
            .network_records
            .iter_mut()
            .find(|r| r.request_id == arc_record.request_id)
        {
            let old_cost = record_body_bytes(existing);
            self.network_total_body_bytes = self
                .network_total_body_bytes
                .saturating_sub(old_cost)
                .saturating_add(new_cost);
            *existing = arc_record;
        } else {
            self.network_records.push_front(arc_record);
            self.network_total_body_bytes = self.network_total_body_bytes.saturating_add(new_cost);
        }

        while self.network_records.len() > MAX_NETWORK_RECORDS
            || (self.network_records.len() > 1
                && self.network_total_body_bytes > MAX_NETWORK_TOTAL_BODY_BYTES)
        {
            if let Some(evicted) = self.network_records.pop_back() {
                let evicted_cost = record_body_bytes(&evicted);
                self.network_total_body_bytes =
                    self.network_total_body_bytes.saturating_sub(evicted_cost);
            }
        }
        self.network_version = self.network_version.wrapping_add(1);
    }

    pub fn sync_network_history_from_session(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session.clone() else {
            return;
        };
        if !matches!(session.mode(), ConnectionMode::AgentAttached) {
            return;
        }
        let epoch = self.session_gen;
        let task = cx.background_executor().spawn(async move {
            let _ = session.set_network_capture(true);
            session.fetch_network_history()
        });
        cx.spawn(async move |this, cx| {
            if let Ok((records, capturing)) = task.await {
                let _ = this.update(cx, |this, cx| {
                    if this.session_gen != epoch {
                        return;
                    }
                    this.network_capturing = capturing;
                    this.network_version = this.network_version.wrapping_add(1);
                    for rec in records {
                        this.upsert_network_record(rec);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn set_network_capture_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.network_capturing = enabled;
        self.network_version = self.network_version.wrapping_add(1);
        if let Some(session) = self.session.clone() {
            cx.background_executor()
                .spawn(async move {
                    let _ = session.set_network_capture(enabled);
                })
                .detach();
        }
        self.set_status(
            StatusLevel::Info,
            if enabled {
                "已恢复网络请求采集"
            } else {
                "已暂停网络请求采集"
            },
        );
        cx.notify();
    }

    pub fn clear_network_records(&mut self, cx: &mut Context<Self>) {
        self.network_records.clear();
        self.network_total_body_bytes = 0;
        self.network_version = self.network_version.wrapping_add(1);
        if let Some(session) = self.session.clone() {
            cx.background_executor()
                .spawn(async move {
                    let _ = session.clear_network_history();
                })
                .detach();
        }
        self.set_status(StatusLevel::Info, "已清空网络请求记录");
        cx.notify();
    }

    pub fn open_or_focus_network_window(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.network_window {
            let ok = handle.update(cx, |_, window, cx| {
                window.activate_window();
                cx.activate(true);
            });
            if ok.is_ok() {
                return;
            }
            self.network_window = None;
        }

        let app_entity = cx.entity();
        let bounds = Bounds::centered(None, size(px(NET_WINDOW_WIDTH), px(NET_WINDOW_HEIGHT)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(NET_WINDOW_MIN_WIDTH), px(NET_WINDOW_MIN_HEIGHT))),
            titlebar: Some(TitlebarOptions {
                title: Some("网络请求 · Android UI Inspector".into()),
                appears_transparent: cfg!(target_os = "macos"),
                traffic_light_position: cfg!(target_os = "macos")
                    .then(|| point(px(14.0), px(15.0))),
            }),
            window_background: if cfg!(target_os = "macos") {
                WindowBackgroundAppearance::Blurred
            } else {
                WindowBackgroundAppearance::Opaque
            },
            focus: true,
            show: true,
            ..Default::default()
        };

        let app_for_close = app_entity.clone();
        let opening = cx.open_window(options, move |window, cx| {
            let close_target = app_for_close.clone();
            window.on_window_should_close(cx, move |_, cx| {
                close_target.update(cx, |this, cx| {
                    this.network_window = None;
                    cx.notify();
                });
                true
            });
            window.activate_window();
            let view = cx.new(|cx| NetworkWindowView::new(app_entity.clone(), window, cx));
            cx.new(|cx| Root::new(view, window, cx))
        });

        let app_for_store = cx.entity();
        cx.spawn(async move |_, cx| {
            if let Ok(handle) = opening.await {
                app_for_store.update(cx, |this, cx| {
                    this.network_window = Some(handle);
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_protocol::NetworkState;
    use std::collections::VecDeque;

    fn make_record(id: u64, body_len: usize) -> NetworkRecord {
        NetworkRecord {
            request_id: id,
            started_at_ms: 1_700_000_000_000 + id as i64,
            tz_offset_ms: 0,
            duration_ms: Some(25),
            state: NetworkState::Completed,
            stack: "OkHttp".into(),
            method: "GET".into(),
            url: format!("https://api.example.com/item/{id}"),
            request_headers: vec![],
            request_body: None,
            request_body_bytes: 0,
            request_body_truncated: false,
            request_body_binary: false,
            request_content_type: None,
            status_code: Some(200),
            status_message: Some("OK".into()),
            response_headers: vec![],
            response_body: Some("x".repeat(body_len)),
            response_body_bytes: body_len as u64,
            response_body_truncated: false,
            response_body_binary: false,
            response_content_type: Some("application/json".into()),
            error: None,
        }
    }

    #[test]
    fn enforces_total_body_budget_by_evicting_oldest_records() {
        let mut records = VecDeque::new();
        let mut total = 0usize;
        // 20 records * 2MB = 40MB > 32MB budget -> oldest evicted until <= 32MB (16 records)
        for id in 1..=20 {
            let rec = make_record(id, 2 * 1024 * 1024);
            let cost = record_body_bytes(&rec);
            records.push_front(rec);
            total += cost;
            while records.len() > MAX_NETWORK_RECORDS
                || (records.len() > 1 && total > MAX_NETWORK_TOTAL_BODY_BYTES)
            {
                if let Some(evicted) = records.pop_back() {
                    total = total.saturating_sub(record_body_bytes(&evicted));
                }
            }
        }
        assert_eq!(records.len(), 16);
        assert_eq!(records.front().unwrap().request_id, 20);
        assert_eq!(records.back().unwrap().request_id, 5);
        assert!(total <= MAX_NETWORK_TOTAL_BODY_BYTES);
    }
}
