use super::{InspectorApp, NetworkSignal, PanelMask, StatusLevel};
use crate::platform;
use crate::views::network_window::NetworkWindowView;
use gpui::{AppContext as _, Context};
use gpui_component::Root;
use inspector_adb::{ConnectionMode, LogLevel};
use inspector_protocol::{NetworkRecord, NetworkState, RequestHeadersStage};
use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Instant;

pub const MAX_NETWORK_RECORDS: usize = 500;
pub const MAX_NETWORK_TOTAL_BODY_BYTES: usize = 32 * 1024 * 1024;

fn record_body_bytes(record: &NetworkRecord) -> usize {
    record.request_body.as_deref().map_or(0, str::len)
        + record.response_body.as_deref().map_or(0, str::len)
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

/// Pure-Rust bounded network ring buffer (zero GPUI dependency) enforcing both record count
/// (`MAX_NETWORK_RECORDS`) and retained body byte budget (`MAX_NETWORK_TOTAL_BODY_BYTES`).
#[derive(Debug, Default)]
pub struct NetworkRingBuffer {
    order: VecDeque<u64>,
    by_id: HashMap<u64, Arc<NetworkRecord>>,
    total_body_bytes: usize,
}

impl NetworkRingBuffer {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.order.len()
    }

    pub fn is_empty(&self) -> bool {
        self.order.is_empty()
    }

    pub fn total_body_bytes(&self) -> usize {
        self.total_body_bytes
    }

    pub fn records_snapshot(&self) -> Vec<Arc<NetworkRecord>> {
        self.order
            .iter()
            .filter_map(|id| self.by_id.get(id).cloned())
            .collect()
    }

    pub fn clear(&mut self) {
        self.order.clear();
        self.by_id.clear();
        self.total_body_bytes = 0;
    }

    /// Upserts a network record in descending `request_id` order (O(1) fast path for live newest
    /// events, ordered insertion for history replay), merges delta payloads, and prevents stale
    /// `Pending` records from overwriting terminal `Completed`/`Failed` records.
    pub fn upsert(&mut self, record: NetworkRecord) {
        let req_id = record.request_id;
        if let Some(prev) = self.by_id.get(&req_id) {
            if record.state == NetworkState::Pending
                && matches!(prev.state, NetworkState::Completed | NetworkState::Failed)
            {
                return;
            }
            let old_cost = record_body_bytes(prev);
            let merged = merge_delta_record(prev, record);
            let new_cost = record_body_bytes(&merged);
            self.total_body_bytes = self
                .total_body_bytes
                .saturating_sub(old_cost)
                .saturating_add(new_cost);
            self.by_id.insert(req_id, Arc::new(merged));
        } else {
            let new_cost = record_body_bytes(&record);
            if self.order.front().is_none_or(|&head| req_id > head) {
                self.order.push_front(req_id);
            } else {
                let pos = self
                    .order
                    .iter()
                    .position(|&id| id < req_id)
                    .unwrap_or(self.order.len());
                self.order.insert(pos, req_id);
            }
            self.by_id.insert(req_id, Arc::new(record));
            self.total_body_bytes = self.total_body_bytes.saturating_add(new_cost);
        }

        while self.order.len() > MAX_NETWORK_RECORDS
            || (self.order.len() > 1 && self.total_body_bytes > MAX_NETWORK_TOTAL_BODY_BYTES)
        {
            if let Some(evicted_id) = self.order.pop_back()
                && let Some(evicted) = self.by_id.remove(&evicted_id)
            {
                let evicted_cost = record_body_bytes(&evicted);
                self.total_body_bytes = self.total_body_bytes.saturating_sub(evicted_cost);
            }
        }
    }

    /// Attaches a reassembled deferred (> 256 KiB) request or response body to an existing record
    /// while maintaining exact retained byte budget accounting.
    pub fn apply_body_ready(&mut self, request_id: u64, is_response: bool, body: Arc<str>) -> bool {
        let Some(prev) = self.by_id.get(&request_id) else {
            return false;
        };
        let old_cost = record_body_bytes(prev);
        let mut updated = (**prev).clone();
        if is_response {
            updated.response_body = Some(body);
        } else {
            updated.request_body = Some(body);
        }
        let new_cost = record_body_bytes(&updated);
        self.total_body_bytes = self
            .total_body_bytes
            .saturating_sub(old_cost)
            .saturating_add(new_cost);
        self.by_id.insert(request_id, Arc::new(updated));
        while self.order.len() > MAX_NETWORK_RECORDS
            || (self.order.len() > 1 && self.total_body_bytes > MAX_NETWORK_TOTAL_BODY_BYTES)
        {
            if let Some(evicted_id) = self.order.pop_back()
                && let Some(evicted) = self.by_id.remove(&evicted_id)
            {
                let evicted_cost = record_body_bytes(&evicted);
                self.total_body_bytes = self.total_body_bytes.saturating_sub(evicted_cost);
            }
        }
        true
    }
}

impl InspectorApp {
    pub fn network_record_count(&self) -> usize {
        self.network_buffer.len()
    }

    pub fn network_records_snapshot(&self) -> Vec<Arc<NetworkRecord>> {
        self.network_buffer.records_snapshot()
    }

    pub(crate) fn notify_network_signal(&self, cx: &mut Context<Self>) {
        let next = NetworkSignal {
            version: self.network_version,
            capturing: self.network_capturing,
            total_count: self.network_buffer.len(),
            hooked_okhttp_count: self.network_hooked_okhttp_count,
            is_connected: self.session.session.is_some(),
            is_read_only: matches!(
                self.connection_mode(),
                Some(ConnectionMode::ReadOnlyFallback { .. })
            ),
            session_epoch: self.network_session_epoch,
            theme_version: self.config.theme_version,
            target_version: self.session.active_package_version,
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
        self.network_buffer.clear();
        self.network_capturing = true;
        self.network_hooked_okhttp_count = 0;
        self.network_session_epoch = self.network_session_epoch.wrapping_add(1);
        self.network_version = self.network_version.wrapping_add(1);
        self.notify_network_signal(cx);
    }

    /// O(1) upsert with delta merging for `Completed`/`Failed` updates that omit duplicate req body.
    pub fn upsert_network_record(&mut self, record: NetworkRecord) {
        self.network_buffer.upsert(record);
        self.network_version = self.network_version.wrapping_add(1);
    }

    pub fn apply_network_body_ready(
        &mut self,
        request_id: u64,
        is_response: bool,
        body: Arc<str>,
    ) -> bool {
        if self
            .network_buffer
            .apply_body_ready(request_id, is_response, body)
        {
            self.network_version = self.network_version.wrapping_add(1);
            true
        } else {
            false
        }
    }

    /// Promotes a deferred (> 256 KiB) network body on user click so 64 KiB chunks jump ahead.
    pub fn prioritize_network_body(&self, request_id: u64, cx: &gpui::App) {
        let Some(session) = self.session.session.clone() else {
            return;
        };
        if !session.is_wire_v2() {
            return;
        }
        cx.background_executor()
            .spawn(async move {
                let _ = session.fetch_network_body(request_id);
            })
            .detach();
    }

    pub fn sync_network_history_from_session(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session.session.clone() else {
            return;
        };
        if !matches!(session.mode(), ConnectionMode::AgentAttached) {
            return;
        }
        let epoch = self.session.session_gen;
        let task = cx.background_executor().spawn(async move {
            let _ = session.set_network_capture(true);
            session.fetch_network_history()
        });
        cx.spawn(async move |this, cx| {
            if let Ok((records, capturing, hooked_okhttp_count)) = task.await {
                let _ = this.update(cx, |this, cx| {
                    if this.session.session_gen != epoch {
                        return;
                    }
                    this.network_capturing = capturing;
                    this.network_hooked_okhttp_count = hooked_okhttp_count;
                    this.network_version = this.network_version.wrapping_add(1);
                    for rec in records {
                        this.upsert_network_record(rec);
                    }
                    this.notify_network_signal(cx);
                    this.notify_panels(PanelMask::TOOLBAR, cx);
                });
            }
        })
        .detach();
    }

    pub fn rescan_network_clients(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.session.session.clone() else {
            return;
        };
        if !matches!(session.mode(), ConnectionMode::AgentAttached) {
            return;
        }
        let epoch = self.session.session_gen;
        self.set_status(StatusLevel::Info, "正在重扫目标进程 OkHttp 客户端...");
        self.notify_panels(PanelMask::STATUS, cx);
        let task = cx
            .background_executor()
            .spawn(async move { session.rescan_network_clients() });
        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.session.session_gen != epoch {
                    return;
                }
                match res {
                    Ok((records, capturing, hooked_okhttp_count)) => {
                        this.network_capturing = capturing;
                        this.network_hooked_okhttp_count = hooked_okhttp_count;
                        this.network_version = this.network_version.wrapping_add(1);
                        for rec in records {
                            this.upsert_network_record(rec);
                        }
                        this.notify_network_signal(cx);
                        this.set_status(
                            StatusLevel::Success,
                            format!("重扫完成：已挂载 {hooked_okhttp_count} 个 OkHttp 客户端"),
                        );
                    }
                    Err(e) => {
                        this.set_status(StatusLevel::Warn, format!("重扫 OkHttp 客户端失败：{e}"));
                    }
                }
                this.notify_panels(PanelMask::TOOLBAR | PanelMask::STATUS, cx);
            });
        })
        .detach();
    }

    pub fn set_network_capture_enabled(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.network_capturing = enabled;
        self.network_version = self.network_version.wrapping_add(1);
        self.notify_network_signal(cx);
        if let Some(session) = self.session.session.clone() {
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
        self.notify_panels(PanelMask::STATUS, cx);
    }

    pub fn clear_network_records(&mut self, cx: &mut Context<Self>) {
        self.network_buffer.clear();
        self.network_session_epoch = self.network_session_epoch.wrapping_add(1);
        self.network_version = self.network_version.wrapping_add(1);
        self.notify_network_signal(cx);
        if let Some(session) = self.session.session.clone() {
            cx.background_executor()
                .spawn(async move {
                    let _ = session.clear_network_history();
                })
                .detach();
        }
        self.set_status(StatusLevel::Info, "已清空网络请求记录");
        self.notify_panels(PanelMask::TOOLBAR | PanelMask::STATUS, cx);
    }

    pub fn mark_network_window_hidden(&mut self, cx: &mut Context<Self>) {
        self.network_window_visible = false;
        self.notify_panels(PanelMask::TOOLBAR, cx);
    }

    pub fn open_or_focus_network_window(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.network_window {
            let was_visible = self.network_window_visible;
            let t0 = Instant::now();
            let ok = handle.update(cx, |_, window, cx| {
                platform::show_and_focus_window(window);
                cx.activate(true);
            });
            if ok.is_ok() {
                self.network_window_visible = true;
                if !was_visible {
                    let elapsed_us = t0.elapsed().as_micros() as u64;
                    self.last_network_reopen_us = Some(elapsed_us);
                    let elapsed_ms = elapsed_us as f64 / 1000.0;
                    self.push_adb_log(
                        LogLevel::Info,
                        "Window",
                        format!(
                            "复用独立网络窗口完成（耗时 {elapsed_ms:.2} ms / {elapsed_us} µs）"
                        ),
                    );
                    self.set_status(
                        StatusLevel::Success,
                        format!("已复用网络请求窗口（{elapsed_ms:.2} ms）"),
                    );
                    self.notify_panels(PanelMask::TOOLBAR | PanelMask::STATUS, cx);
                }
                return;
            }
            self.network_window = None;
            self.network_window_visible = false;
        }

        let app_entity = cx.entity();
        let options = platform::network_window_options(cx);

        let app_for_close = app_entity.clone();
        let opening = cx.open_window(options, move |window, cx| {
            let close_target = app_for_close.clone();
            window.on_window_should_close(cx, move |window, cx| {
                if platform::hide_window(window) {
                    close_target.update(cx, |this, cx| {
                        this.mark_network_window_hidden(cx);
                    });
                    false
                } else {
                    close_target.update(cx, |this, cx| {
                        this.network_window = None;
                        this.network_window_visible = false;
                        this.notify_panels(PanelMask::TOOLBAR, cx);
                    });
                    true
                }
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
                    this.network_window_visible = true;
                    this.notify_panels(PanelMask::TOOLBAR, cx);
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
            response_body: Some("x".repeat(body_len).into()),
            response_body_bytes: body_len as u64,
            response_body_truncated: false,
            response_body_binary: false,
            response_content_type: Some("application/json".into()),
            error: None,
            delta_update: false,
        }
    }

    #[test]
    fn ring_buffer_enforces_total_body_budget_by_evicting_oldest_records() {
        let mut buf = NetworkRingBuffer::new();
        for id in 1..=20 {
            let mut rec = make_record(id, 2 * 1024 * 1024);
            rec.request_body = None;
            buf.upsert(rec);
        }
        let snap = buf.records_snapshot();
        assert_eq!(buf.len(), 16);
        assert_eq!(snap.len(), 16);
        assert_eq!(snap.first().unwrap().request_id, 20);
        assert_eq!(snap.last().unwrap().request_id, 5);
        assert_eq!(buf.total_body_bytes(), MAX_NETWORK_TOTAL_BODY_BYTES);
    }

    #[test]
    fn ring_buffer_enforces_max_record_count_and_clear_resets_budget() {
        let mut buf = NetworkRingBuffer::new();
        let total_inserted = (MAX_NETWORK_RECORDS + 25) as u64;
        for id in 1..=total_inserted {
            let mut rec = make_record(id, 10);
            rec.request_body = Some("abcd".into());
            buf.upsert(rec);
        }
        let snap = buf.records_snapshot();
        assert_eq!(buf.len(), MAX_NETWORK_RECORDS);
        assert_eq!(snap.first().unwrap().request_id, total_inserted);
        assert_eq!(snap.last().unwrap().request_id, 26);
        assert_eq!(buf.total_body_bytes(), MAX_NETWORK_RECORDS * 14);
        buf.clear();
        assert_eq!(buf.len(), 0);
        assert_eq!(buf.total_body_bytes(), 0);
        assert!(buf.records_snapshot().is_empty());
    }

    #[test]
    fn ring_buffer_delta_upsert_merges_and_reconciles_body_byte_accounting() {
        let mut buf = NetworkRingBuffer::new();
        let mut pending = NetworkRecord {
            state: NetworkState::Pending,
            status_code: None,
            response_body: None,
            response_body_bytes: 0,
            ..make_record(7, 0)
        };
        pending.request_body = Some("r".repeat(100).into());
        buf.upsert(pending);
        assert_eq!(buf.total_body_bytes(), 100);

        let delta = NetworkRecord {
            request_headers: vec![],
            request_body: None,
            request_body_bytes: 0,
            request_content_type: None,
            delta_update: true,
            ..make_record(7, 250)
        };
        buf.upsert(delta);
        assert_eq!(buf.total_body_bytes(), 350);
        let merged = &buf.records_snapshot()[0];
        assert!(!merged.delta_update);
        assert_eq!(merged.request_headers.len(), 1);
        assert_eq!(merged.request_body.as_deref().map(str::len), Some(100));
        assert_eq!(merged.response_body.as_deref().map(str::len), Some(250));

        let smaller = NetworkRecord {
            request_body: None,
            delta_update: true,
            ..make_record(7, 40)
        };
        buf.upsert(smaller);
        assert_eq!(buf.total_body_bytes(), 140);
    }

    #[test]
    fn ring_buffer_delta_upsert_triggers_budget_eviction_when_response_grows() {
        let mut buf = NetworkRingBuffer::new();
        for id in 1..=16 {
            let mut rec = make_record(id, 2 * 1024 * 1024);
            rec.request_body = None;
            buf.upsert(rec);
        }
        let mut pending = make_record(17, 0);
        pending.state = NetworkState::Pending;
        pending.request_body = None;
        pending.response_body = None;
        buf.upsert(pending);
        assert_eq!(buf.len(), 17);

        let mut delta = make_record(17, 2 * 1024 * 1024);
        delta.request_body = None;
        delta.delta_update = true;
        buf.upsert(delta);
        assert_eq!(buf.len(), 16);
        assert_eq!(buf.records_snapshot().last().unwrap().request_id, 2);
        assert_eq!(buf.total_body_bytes(), MAX_NETWORK_TOTAL_BODY_BYTES);
    }

    #[test]
    fn delta_update_with_final_wire_headers_replaces_pending_headers_and_keeps_body() {
        let mut buf = NetworkRingBuffer::new();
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
            ],
            request_headers_stage: RequestHeadersStage::Application,
            status_code: None,
            response_body: None,
            response_body_bytes: 0,
            ..make_record(8, 0)
        };
        buf.upsert(pending);
        let delta = NetworkRecord {
            request_headers: vec![
                HttpHeader {
                    name: "Host".into(),
                    value: "api.example.com".into(),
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
        buf.upsert(delta);
        let merged = &buf.records_snapshot()[0];
        assert_eq!(merged.request_headers_stage, RequestHeadersStage::Wire);
        assert_eq!(merged.request_headers[1].name, "dev-trace-id");
        assert_eq!(merged.request_body.as_deref(), Some("{\"a\":1}"));
    }

    #[test]
    fn pre_connect_failed_delta_preserves_application_stage_instead_of_claiming_wire() {
        let mut buf = NetworkRingBuffer::new();
        let pending = NetworkRecord {
            state: NetworkState::Pending,
            request_headers: vec![HttpHeader {
                name: "businessTag".into(),
                value: "APP-API".into(),
            }],
            request_headers_stage: RequestHeadersStage::Application,
            status_code: None,
            response_body: None,
            response_body_bytes: 0,
            ..make_record(9, 0)
        };
        buf.upsert(pending);
        let failed_delta = NetworkRecord {
            state: NetworkState::Failed,
            request_headers: vec![],
            request_headers_stage: RequestHeadersStage::default(),
            request_body: None,
            request_body_bytes: 0,
            request_content_type: None,
            status_code: None,
            status_message: None,
            response_body: None,
            response_body_bytes: 0,
            error: Some("SSLHandshakeException".into()),
            delta_update: true,
            ..make_record(9, 0)
        };
        buf.upsert(failed_delta);
        let merged = &buf.records_snapshot()[0];
        assert_eq!(merged.state, NetworkState::Failed);
        assert_eq!(
            merged.request_headers_stage,
            RequestHeadersStage::Application
        );
    }

    #[test]
    fn history_replay_sorts_descending_by_request_id_and_pending_never_overwrites_terminal_state() {
        let mut buf = NetworkRingBuffer::new();
        let mut live_105 = make_record(105, 64);
        live_105.status_code = Some(201);
        buf.upsert(live_105);
        for id in [101, 102, 103] {
            buf.upsert(make_record(id, 16));
        }
        let mut stale_pending = make_record(105, 0);
        stale_pending.state = NetworkState::Pending;
        stale_pending.status_code = None;
        stale_pending.response_body = None;
        buf.upsert(stale_pending);
        let snap = buf.records_snapshot();
        assert_eq!(snap[0].request_id, 105);
        assert_eq!(snap[0].state, NetworkState::Completed);
        assert_eq!(snap[0].status_code, Some(201));
    }

    #[test]
    fn merge_delta_record_reuses_request_body_arc_without_deep_copy() {
        let mut buf = NetworkRingBuffer::new();
        let big_body: Arc<str> = Arc::from("x".repeat(2 * 1024 * 1024));
        let mut pending = NetworkRecord {
            state: NetworkState::Pending,
            status_code: None,
            response_body: None,
            response_body_bytes: 0,
            ..make_record(42, 0)
        };
        pending.request_body = Some(Arc::clone(&big_body));
        pending.request_body_bytes = big_body.len() as u64;
        buf.upsert(pending);

        let resp_body: Arc<str> = Arc::from(r#"{"status":"ok"}"#);
        let delta = NetworkRecord {
            request_headers: vec![],
            request_body: None,
            request_body_bytes: 0,
            request_content_type: None,
            response_body: Some(Arc::clone(&resp_body)),
            response_body_bytes: resp_body.len() as u64,
            delta_update: true,
            ..make_record(42, 0)
        };
        buf.upsert(delta);

        let merged = &buf.records_snapshot()[0];
        let merged_req = merged.request_body.as_ref().expect("merged request_body");
        let merged_resp = merged.response_body.as_ref().expect("merged response_body");
        assert!(
            Arc::ptr_eq(merged_req, &big_body),
            "merge_delta_record must reuse Arc<str> pointer without 2MB deep copy"
        );
        assert!(
            Arc::ptr_eq(merged_resp, &resp_body),
            "response_body Arc<str> must be retained without deep copy"
        );
    }
}
