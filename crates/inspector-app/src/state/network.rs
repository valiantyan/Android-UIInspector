use super::{InspectorApp, NetworkSignal, StatusLevel};
use crate::views::network_window::NetworkWindowView;
use gpui::{
    AppContext as _, Bounds, Context, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowOptions, point, px, size,
};
use gpui_component::Root;
use inspector_adb::ConnectionMode;
use inspector_protocol::{NetworkRecord, RequestHeadersStage};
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

fn merge_delta_record(prev: &NetworkRecord, mut next: NetworkRecord) -> NetworkRecord {
    if next.delta_update {
        if next.request_headers.is_empty() && !prev.request_headers.is_empty() {
            next.request_headers = prev.request_headers.clone();
            if prev.request_headers_stage == RequestHeadersStage::Application {
                next.request_headers_stage = RequestHeadersStage::Application;
            }
        }
        if next.request_body.is_none() && prev.request_body.is_some() {
            next.request_body = prev.request_body.clone();
            next.request_body_bytes = prev.request_body_bytes;
            next.request_body_truncated = prev.request_body_truncated;
            next.request_body_binary = prev.request_body_binary;
            next.request_content_type = prev.request_content_type.clone();
        }
        next.delta_update = false;
    }
    next
}

impl InspectorApp {
    pub fn network_record_count(&self) -> usize {
        self.network_order.len()
    }

    pub fn network_records_snapshot(&self) -> Vec<Arc<NetworkRecord>> {
        self.network_order
            .iter()
            .filter_map(|id| self.network_by_id.get(id).cloned())
            .collect()
    }

    pub(super) fn notify_network_signal(&self, cx: &mut Context<Self>) {
        let next = NetworkSignal {
            version: self.network_version,
            capturing: self.network_capturing,
            total_count: self.network_order.len(),
        };
        let sig = self.network_signal.clone();
        sig.update(cx, |s, cx| {
            if *s != next {
                *s = next;
                cx.notify();
            }
        });
    }

    pub fn reset_network_state(&mut self, cx: &mut Context<Self>) {
        self.network_order.clear();
        self.network_by_id.clear();
        self.network_total_body_bytes = 0;
        self.network_capturing = true;
        self.network_version = self.network_version.wrapping_add(1);
        self.notify_network_signal(cx);
    }

    /// O(1) upsert with delta merging for `Completed`/`Failed` updates that omit duplicate req body.
    pub fn upsert_network_record(&mut self, record: NetworkRecord) {
        let req_id = record.request_id;
        if let Some(prev) = self.network_by_id.get(&req_id) {
            let old_cost = record_body_bytes(prev);
            let merged = merge_delta_record(prev, record);
            let new_cost = record_body_bytes(&merged);
            self.network_total_body_bytes = self
                .network_total_body_bytes
                .saturating_sub(old_cost)
                .saturating_add(new_cost);
            self.network_by_id.insert(req_id, Arc::new(merged));
        } else {
            let new_cost = record_body_bytes(&record);
            self.network_order.push_front(req_id);
            self.network_by_id.insert(req_id, Arc::new(record));
            self.network_total_body_bytes = self.network_total_body_bytes.saturating_add(new_cost);
        }

        while self.network_order.len() > MAX_NETWORK_RECORDS
            || (self.network_order.len() > 1
                && self.network_total_body_bytes > MAX_NETWORK_TOTAL_BODY_BYTES)
        {
            if let Some(evicted_id) = self.network_order.pop_back()
                && let Some(evicted) = self.network_by_id.remove(&evicted_id)
            {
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
                    this.notify_network_signal(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn set_network_capture_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.network_capturing = enabled;
        self.network_version = self.network_version.wrapping_add(1);
        self.notify_network_signal(cx);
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
        self.network_order.clear();
        self.network_by_id.clear();
        self.network_total_body_bytes = 0;
        self.network_version = self.network_version.wrapping_add(1);
        self.notify_network_signal(cx);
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
    use inspector_protocol::{HttpHeader, NetworkState};
    use std::collections::{HashMap, VecDeque};

    fn make_record(id: u64, body_len: usize) -> NetworkRecord {
        NetworkRecord {
            request_id: id,
            started_at_ms: 1_700_000_000_000 + id as i64,
            tz_offset_ms: 0,
            duration_ms: Some(25),
            state: NetworkState::Completed,
            stack: "OkHttp".into(),
            method: "POST".into(),
            url: format!("https://api.example.com/item/{id}"),
            request_headers: vec![HttpHeader {
                name: "X-Demo".into(),
                value: "1".into(),
            }],
            request_headers_stage: RequestHeadersStage::Wire,
            request_body: Some("{\"a\":1}".into()),
            request_body_bytes: 7,
            request_body_truncated: false,
            request_body_binary: false,
            request_content_type: Some("application/json".into()),
            status_code: Some(200),
            status_message: Some("OK".into()),
            response_headers: vec![],
            response_body: Some("x".repeat(body_len)),
            response_body_bytes: body_len as u64,
            response_body_truncated: false,
            response_body_binary: false,
            response_content_type: Some("application/json".into()),
            error: None,
            delta_update: false,
        }
    }

    #[test]
    fn enforces_total_body_budget_by_evicting_oldest_records() {
        let mut order = VecDeque::new();
        let mut by_id = HashMap::new();
        let mut total = 0usize;
        // 20 records * 2MB = 40MB > 32MB budget -> oldest evicted until <= 32MB (16 records)
        for id in 1..=20 {
            let mut rec = make_record(id, 2 * 1024 * 1024);
            rec.request_body = None;
            let cost = record_body_bytes(&rec);
            order.push_front(id);
            by_id.insert(id, Arc::new(rec));
            total += cost;
            while order.len() > MAX_NETWORK_RECORDS
                || (order.len() > 1 && total > MAX_NETWORK_TOTAL_BODY_BYTES)
            {
                if let Some(evicted_id) = order.pop_back()
                    && let Some(evicted) = by_id.remove(&evicted_id)
                {
                    total = total.saturating_sub(record_body_bytes(&evicted));
                }
            }
        }
        assert_eq!(order.len(), 16);
        assert_eq!(by_id.len(), 16);
        assert_eq!(*order.front().unwrap(), 20);
        assert_eq!(*order.back().unwrap(), 5);
        assert!(total <= MAX_NETWORK_TOTAL_BODY_BYTES);
    }

    #[test]
    fn merges_delta_update_preserving_pending_request_headers_and_body() {
        let pending = NetworkRecord {
            state: NetworkState::Pending,
            status_code: None,
            response_body: None,
            response_body_bytes: 0,
            ..make_record(7, 0)
        };
        let delta = NetworkRecord {
            request_headers: vec![],
            request_body: None,
            request_body_bytes: 0,
            request_content_type: None,
            delta_update: true,
            ..make_record(7, 128)
        };
        let merged = merge_delta_record(&pending, delta);
        assert!(!merged.delta_update);
        assert_eq!(merged.request_headers.len(), 1);
        assert_eq!(merged.request_body.as_deref(), Some("{\"a\":1}"));
        assert_eq!(merged.response_body.as_ref().map(String::len), Some(128));
    }

    #[test]
    fn delta_update_with_final_wire_headers_replaces_pending_headers_and_keeps_body() {
        let pending = NetworkRecord {
            state: NetworkState::Pending,
            request_headers: vec![
                HttpHeader {
                    name: "traceId".into(),
                    value: String::new(),
                },
                HttpHeader {
                    name: "rawTraceId".into(),
                    value: String::new(),
                },
                HttpHeader {
                    name: "businessTag".into(),
                    value: "APP-API".into(),
                },
            ],
            request_headers_stage: RequestHeadersStage::Application,
            status_code: None,
            response_body: None,
            response_body_bytes: 0,
            ..make_record(8, 0)
        };
        let delta = NetworkRecord {
            request_headers: vec![
                HttpHeader {
                    name: "Host".into(),
                    value: "api.example.com".into(),
                },
                HttpHeader {
                    name: "User-Agent".into(),
                    value: "okhttp/4.11.0".into(),
                },
                HttpHeader {
                    name: "dev-trace-id".into(),
                    value: "e58992d624544ef68a1daedf0b539706".into(),
                },
            ],
            request_headers_stage: RequestHeadersStage::Wire,
            request_body: None,
            request_body_bytes: 0,
            request_content_type: None,
            delta_update: true,
            ..make_record(8, 64)
        };
        let merged = merge_delta_record(&pending, delta);
        assert!(!merged.delta_update);
        assert_eq!(merged.request_headers_stage, RequestHeadersStage::Wire);
        let names: Vec<&str> = merged
            .request_headers
            .iter()
            .map(|h| h.name.as_str())
            .collect();
        assert_eq!(names, vec!["Host", "User-Agent", "dev-trace-id"]);
        assert_eq!(
            merged.request_headers[2].value,
            "e58992d624544ef68a1daedf0b539706"
        );
        assert_eq!(merged.request_body.as_deref(), Some("{\"a\":1}"));
        assert_eq!(merged.response_body.as_ref().map(String::len), Some(64));
    }

    #[test]
    fn pre_connect_failed_delta_preserves_application_stage_instead_of_claiming_wire() {
        let pending = NetworkRecord {
            state: NetworkState::Pending,
            request_headers: vec![
                HttpHeader {
                    name: "traceId".into(),
                    value: String::new(),
                },
                HttpHeader {
                    name: "rawTraceId".into(),
                    value: String::new(),
                },
                HttpHeader {
                    name: "businessTag".into(),
                    value: "APP-API".into(),
                },
            ],
            request_headers_stage: RequestHeadersStage::Application,
            status_code: None,
            response_body: None,
            response_body_bytes: 0,
            ..make_record(9, 0)
        };
        let failed_delta = NetworkRecord {
            state: NetworkState::Failed,
            request_headers: vec![],
            // Even if a delta omits request_headers_stage (defaulting to Wire) while inheriting
            // Pending's Application headers, merge_delta_record must keep Application stage.
            request_headers_stage: RequestHeadersStage::default(),
            request_body: None,
            request_body_bytes: 0,
            request_content_type: None,
            status_code: None,
            status_message: None,
            response_body: None,
            response_body_bytes: 0,
            error: Some("SSLHandshakeException: Trust anchor not found".into()),
            delta_update: true,
            ..make_record(9, 0)
        };
        let merged = merge_delta_record(&pending, failed_delta);
        assert_eq!(merged.state, NetworkState::Failed);
        assert_eq!(
            merged.request_headers_stage,
            RequestHeadersStage::Application
        );
        assert_eq!(merged.request_headers.len(), 3);
    }
}
