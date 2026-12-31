use super::{InspectorApp, PageBadge, PanelMask, StatusLevel};
use crate::platform::window_kind_label;
use gpui::{Context, PathPromptOptions, Window};
use inspector_adb::LogLevel;
use inspector_protocol::{NodeRef, NodeSourceInfo, NodeSourceRef, Snapshot};
use inspector_source::{
    SourceLocation, evict_source_index, get_or_load_source_index, is_framework_class,
    normalize_fqcn, open_in_ide, rebuild_source_index as rebuild_cached_source_index,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceRootStatus {
    Unconfigured,
    Checking,
    Valid,
    Missing,
}

/// Pure non-blocking cache for `current_project_root().is_dir()` so GPUI `render()` never performs
/// synchronous filesystem `stat(2)` calls.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SourceRootValidityCache {
    checked_root: Option<PathBuf>,
    valid: bool,
    epoch: u64,
}

impl SourceRootValidityCache {
    pub(crate) fn status_for(&self, root: Option<&Path>) -> SourceRootStatus {
        let Some(root) = root else {
            return SourceRootStatus::Unconfigured;
        };
        if self.checked_root.as_deref() == Some(root) {
            if self.valid {
                SourceRootStatus::Valid
            } else {
                SourceRootStatus::Missing
            }
        } else {
            SourceRootStatus::Checking
        }
    }

    pub(crate) fn begin_check(
        &mut self,
        root: Option<&Path>,
        force: bool,
    ) -> Option<(PathBuf, u64)> {
        let Some(root) = root else {
            self.clear();
            return None;
        };
        if !force && self.checked_root.as_deref() == Some(root) {
            return None;
        }
        self.epoch = self.epoch.wrapping_add(1);
        Some((root.to_path_buf(), self.epoch))
    }

    pub(crate) fn apply_check_result(&mut self, epoch: u64, root: &Path, is_dir: bool) -> bool {
        if epoch != self.epoch {
            return false;
        }
        let changed = self.checked_root.as_deref() != Some(root) || self.valid != is_dir;
        self.checked_root = Some(root.to_path_buf());
        self.valid = is_dir;
        changed
    }

    pub(crate) fn mark_valid(&mut self, root: PathBuf) {
        self.epoch = self.epoch.wrapping_add(1);
        self.checked_root = Some(root);
        self.valid = true;
    }

    pub(crate) fn mark_invalid(&mut self, root: &Path) {
        self.epoch = self.epoch.wrapping_add(1);
        self.checked_root = Some(root.to_path_buf());
        self.valid = false;
    }

    pub(crate) fn clear(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.checked_root = None;
        self.valid = false;
    }
}

impl InspectorApp {
    pub fn current_package_name(&self) -> Option<String> {
        if let Some(snap) = &self.snapshot.snapshot {
            return Some(snap.package_name().to_string());
        }
        self.session
            .selected_process_idx
            .and_then(|i| self.session.processes.get(i))
            .map(|p| {
                p.package_name
                    .split(':')
                    .next()
                    .unwrap_or(&p.package_name)
                    .to_string()
            })
    }

    pub fn current_project_root(&self) -> Option<PathBuf> {
        if let Some(pkg) = self.current_package_name()
            && let Some(p) = self.config.source_config.root_for_package(&pkg)
        {
            return Some(p.clone());
        }
        None
    }

    pub fn source_root_status(&self) -> SourceRootStatus {
        let root = self.current_project_root();
        self.config.source_root_cache.status_for(root.as_deref())
    }

    pub fn has_valid_source_root(&self) -> bool {
        self.source_root_status() == SourceRootStatus::Valid
    }

    pub fn is_source_root_missing(&self) -> bool {
        self.source_root_status() == SourceRootStatus::Missing
    }

    pub fn refresh_source_root_validity(&mut self, force: bool, cx: &mut Context<Self>) {
        let root = self.current_project_root();
        let Some((path, epoch)) = self
            .config
            .source_root_cache
            .begin_check(root.as_deref(), force)
        else {
            return;
        };
        let path_for_bg = path.clone();
        let task = cx
            .background_executor()
            .spawn(async move { path_for_bg.is_dir() });
        cx.spawn(async move |this, cx| {
            let is_dir = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.current_project_root().as_deref() != Some(path.as_path()) {
                    return;
                }
                if this
                    .config
                    .source_root_cache
                    .apply_check_result(epoch, &path, is_dir)
                {
                    this.notify_panels(
                        PanelMask::SHELL
                            | PanelMask::TOOLBAR
                            | PanelMask::TREE
                            | PanelMask::PROPERTY,
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub fn refresh_installed_ides_async(&mut self, cx: &mut Context<Self>) {
        let task = cx
            .background_executor()
            .spawn(async move { inspector_source::detect_installed_ides() });
        cx.spawn(async move |this, cx| {
            let ides = task.await;
            let _ = this.update(cx, |this, cx| {
                let mut changed = this.config.installed_ides != ides;
                this.config.installed_ides = ides;
                if this.config.source_config.ide_path.is_none()
                    && let Some(default_ide) = this.config.installed_ides.first().cloned()
                {
                    this.config.source_config.ide_path = Some(default_ide);
                    changed = true;
                }
                if changed {
                    this.notify_panels(PanelMask::SHELL | PanelMask::TOOLBAR, cx);
                }
            });
        })
        .detach();
    }

    pub fn set_project_root_dir(&mut self, dir: PathBuf, cx: &mut Context<Self>) {
        let Some(target_pkg) = self.current_package_name() else {
            return;
        };
        self.config.source_root_validate_gen = self.config.source_root_validate_gen.wrapping_add(1);
        let req_gen = self.config.source_root_validate_gen;
        self.set_status(
            StatusLevel::Info,
            format!("正在校验源码目录: {}", dir.display()),
        );
        self.notify_panels(PanelMask::STATUS, cx);

        let dir_for_bg = dir.clone();
        let task = cx
            .background_executor()
            .spawn(async move { inspector_source::validate_source_root(&dir_for_bg) });
        cx.spawn(async move |this, cx| {
            let validation = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.config.source_root_validate_gen != req_gen {
                    return;
                }
                if let Err(msg) = validation {
                    this.set_status(StatusLevel::Error, msg);
                    this.notify_panels(PanelMask::STATUS, cx);
                    return;
                }
                this.config
                    .source_config
                    .package_roots
                    .insert(target_pkg.clone(), dir.clone());
                this.config.source_config.push_recent_root(dir.clone());
                this.config.source_root_cache.mark_valid(dir.clone());
                this.config.source_index = None;
                this.config.source_index_building_root = None;
                this.save_source_config(cx);
                this.prewarm_source_index(dir.clone(), cx);
                this.set_status(
                    StatusLevel::Success,
                    format!("已为 {target_pkg} 关联源码目录: {}", dir.display()),
                );
                this.notify_panels(PanelMask::ALL, cx);
            });
        })
        .detach();
    }

    pub fn rebuild_source_index(&mut self, cx: &mut Context<Self>) {
        self.refresh_source_root_validity(true, cx);
        if let Some(root) = self.current_project_root() {
            self.set_status(
                StatusLevel::Info,
                format!("正在重建源码索引: {}", root.display()),
            );
            self.config.source_index = None;
            self.config.source_index_building_root = Some(root.clone());
            let target_root = root.clone();
            let task = cx
                .background_executor()
                .spawn(async move { rebuild_cached_source_index(&target_root) });
            cx.spawn(async move |this, cx| {
                let built = task.await;
                let _ = this.update(cx, |this, cx| {
                    if this.config.source_index_building_root.as_ref() == Some(&root) {
                        this.config.source_index_building_root = None;
                    }
                    if this.current_project_root().as_deref() == Some(root.as_path()) {
                        let files = built.file_count();
                        this.config.source_index = Some(built);
                        this.set_status(
                            StatusLevel::Success,
                            format!("源码索引重建完成（{files} 个文件）"),
                        );
                        this.notify_panels(PanelMask::STATUS, cx);
                    }
                });
            })
            .detach();
            self.notify_panels(PanelMask::STATUS, cx);
        }
    }

    pub fn save_source_config(&self, cx: &mut Context<Self>) {
        let Some(path) = self.config.config_path.clone() else {
            return;
        };
        let cfg = self.config.source_config.clone();
        let task = cx
            .background_executor()
            .spawn(async move { cfg.save_to(&path) });
        cx.spawn(async move |this, cx| {
            if let Err(e) = task.await {
                let _ = this.update(cx, |this, cx| {
                    this.push_adb_log(LogLevel::Warn, "Config", format!("保存配置失败: {e}"));
                    this.notify_panels(PanelMask::STATUS, cx);
                });
            }
        })
        .detach();
    }

    pub fn pick_project_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.current_package_name().is_none() {
            self.set_status(StatusLevel::Warn, "请先选择一个 Debug App 再关联源码目录");
            self.notify_panels(PanelMask::STATUS, cx);
            return;
        };
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择 Android 项目源码根目录".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(dir) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, _window, cx| {
                    this.set_project_root_dir(dir, cx);
                });
            }
        })
        .detach();
    }

    pub fn clear_project_root(&mut self, cx: &mut Context<Self>) {
        if let Some(pkg) = self.current_package_name() {
            let old_root = self.config.source_config.package_roots.remove(&pkg);
            self.config.source_root_cache.clear();
            self.config.source_index = None;
            self.config.source_index_building_root = None;
            if let Some(root) = old_root {
                cx.background_executor()
                    .spawn(async move {
                        evict_source_index(&root);
                    })
                    .detach();
            }
            self.save_source_config(cx);
            self.set_status(StatusLevel::Info, format!("已清除 {pkg} 的源码目录关联"));
            self.notify_panels(PanelMask::ALL, cx);
        }
    }

    pub fn pick_ide_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("选择要跳转的 IDE 应用（如 /Applications/Android Studio.app）".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await
                && let Some(ide_path) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, _window, cx| {
                    this.config.source_config.ide_path = Some(ide_path);
                    this.save_source_config(cx);
                    let ide_name = this.config.source_config.ide_display_name();
                    this.set_status(
                        StatusLevel::Success,
                        format!("代码跳转 IDE 已设为 {ide_name}"),
                    );
                    this.notify_panels(
                        PanelMask::SHELL | PanelMask::TOOLBAR | PanelMask::STATUS,
                        cx,
                    );
                });
            }
        })
        .detach();
    }

    pub fn prewarm_source_index(&mut self, root: PathBuf, cx: &mut Context<Self>) {
        if self
            .config
            .source_index
            .as_ref()
            .is_some_and(|idx| idx.root == root)
            || self.config.source_index_building_root.as_ref() == Some(&root)
        {
            return;
        }
        self.config.source_index_building_root = Some(root.clone());
        let target_root = root.clone();
        let task = cx
            .background_executor()
            .spawn(async move { get_or_load_source_index(&target_root) });
        cx.spawn(async move |this, cx| {
            let built = task.await;
            let _ = this.update(cx, |this, _| {
                if this.config.source_index_building_root.as_ref() == Some(&root) {
                    this.config.source_index_building_root = None;
                }
                if this.current_project_root().as_deref() == Some(root.as_path()) {
                    this.config.source_index = Some(built);
                }
            });
        })
        .detach();
    }

    /// O(depth) owner page lookup directly on the flat Arena Snapshot (nearest concrete Fragment, else enclosing Window).
    pub fn selected_owner_page(&self) -> Option<(String, String)> {
        let id = self.selection.selected_node_id?;
        let snap = self.snapshot.snapshot.as_ref()?;
        let (win, chain) = snap.node_path_with_window(id)?;
        for node in chain {
            if let Some(frag) = node.fragment_name()
                && !is_placeholder_fragment(frag)
            {
                return Some(("Fragment".into(), frag.to_string()));
            }
        }
        let kind = window_kind_label(win.kind);
        let fqcn = normalize_fqcn(snap.window_title(win));
        Some((kind.into(), fqcn))
    }

    fn selected_window_fqcn(&self) -> Option<String> {
        let id = self.selection.selected_node_id?;
        let snap = self.snapshot.snapshot.as_ref()?;
        let win_idx = snap.window_idx(id)?;
        snap.windows
            .get(win_idx)
            .map(|w| normalize_fqcn(snap.window_title(w)))
    }

    pub fn jump_to_fqcn(
        &mut self,
        fqcn: &str,
        label: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(root) = self
            .current_project_root()
            .filter(|_| self.has_valid_source_root())
        else {
            self.set_status(
                StatusLevel::Warn,
                "未关联有效源码目录，无法跳转代码；可在顶部页面条右侧「关联源码目录…」中按需关联",
            );
            self.notify_panels(PanelMask::STATUS, cx);
            return;
        };
        let clean = normalize_fqcn(fqcn);
        let label_owned = label.to_string();
        let cached = self
            .config
            .source_index
            .clone()
            .filter(|idx| idx.root == root);
        let ide_path = self.config.source_config.ide_path.clone();
        let ide_name = self.config.source_config.ide_display_name();

        self.set_status(
            StatusLevel::Info,
            format!("正在定位 {label_owned} {clean} ..."),
        );
        self.notify_panels(PanelMask::STATUS, cx);

        let task = cx.background_executor().spawn(async move {
            if !root.is_dir() {
                return Err(root);
            }
            let idx = cached.unwrap_or_else(|| get_or_load_source_index(&root));
            let loc = idx.resolve_class_fqcn(&clean, &label_owned);
            let launch_res = match (&loc, &ide_path) {
                (Some(l), Some(ide)) => Some(open_in_ide(ide, l)),
                _ => None,
            };
            Ok((idx, loc, launch_res, clean, label_owned, ide_name))
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| match res {
                Err(missing_root) => {
                    this.config.source_root_cache.mark_invalid(&missing_root);
                    this.set_status(
                        StatusLevel::Warn,
                        "关联的源码目录已不存在，请在顶部页面条右侧「关联源码目录…」中重新关联",
                    );
                    this.notify_panels(
                        PanelMask::TOOLBAR | PanelMask::PROPERTY | PanelMask::STATUS,
                        cx,
                    );
                }
                Ok((idx, loc, launch_res, clean, label_owned, ide_name)) => {
                    if this.current_project_root().as_deref() == Some(idx.root.as_path()) {
                        this.config.source_index = Some(idx);
                    }
                    this.apply_jump_result(
                        loc,
                        launch_res,
                        &ide_name,
                        format!("未找到 {label_owned} 类 {clean}"),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub fn jump_to_code(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(node) = self.selected_node().map(NodeRef::to_source_info) else {
            return;
        };
        let Some(root) = self
            .current_project_root()
            .filter(|_| self.has_valid_source_root())
        else {
            self.set_status(
                StatusLevel::Warn,
                "未关联有效源码目录，无法跳转代码；可在顶部页面条右侧「关联源码目录…」中按需关联",
            );
            self.notify_panels(PanelMask::STATUS, cx);
            return;
        };

        let owner_fqcn = self.selected_owner_page().map(|(_, f)| f);
        let win_fqcn = self.selected_window_fqcn();
        let ancestors: Vec<NodeSourceInfo> = self
            .snapshot
            .snapshot
            .as_ref()
            .and_then(|s| s.node_path_with_window(node.node_id))
            .map(|(_, chain)| {
                chain
                    .into_iter()
                    .skip(1)
                    .map(NodeRef::to_source_info)
                    .collect()
            })
            .unwrap_or_default();
        let cached = self
            .config
            .source_index
            .clone()
            .filter(|idx| idx.root == root);
        let ide_path = self.config.source_config.ide_path.clone();
        let ide_name = self.config.source_config.ide_display_name();
        let hint_name = node
            .res_id_name
            .clone()
            .unwrap_or_else(|| node.simple_name.clone());

        self.set_status(StatusLevel::Info, format!("正在定位 {hint_name} 源码..."));
        self.notify_panels(PanelMask::STATUS, cx);

        let task = cx.background_executor().spawn(async move {
            if !root.is_dir() {
                return Err(root);
            }
            let idx = cached.unwrap_or_else(|| get_or_load_source_index(&root));
            let anc_refs: Vec<NodeSourceRef<'_>> =
                ancestors.iter().map(NodeSourceRef::from).collect();
            let loc = idx
                .resolve_node_source_with_ancestors(&node, &anc_refs, owner_fqcn.as_deref())
                .or_else(|| {
                    win_fqcn
                        .as_deref()
                        .and_then(|title| idx.resolve_class_fqcn(title, "Window"))
                });
            let launch_res = match (&loc, &ide_path) {
                (Some(l), Some(ide)) => Some(open_in_ide(ide, l)),
                _ => None,
            };
            Ok((idx, loc, launch_res, hint_name, ide_name))
        });

        cx.spawn(async move |this, cx| {
            let res = task.await;
            let _ = this.update(cx, |this, cx| match res {
                Err(missing_root) => {
                    this.config.source_root_cache.mark_invalid(&missing_root);
                    this.set_status(
                        StatusLevel::Warn,
                        "关联的源码目录已不存在，请在顶部页面条右侧「关联源码目录…」中重新关联",
                    );
                    this.notify_panels(
                        PanelMask::TOOLBAR | PanelMask::PROPERTY | PanelMask::STATUS,
                        cx,
                    );
                }
                Ok((idx, loc, launch_res, hint_name, ide_name)) => {
                    if this.current_project_root().as_deref() == Some(idx.root.as_path()) {
                        this.config.source_index = Some(idx);
                    }
                    this.apply_jump_result(
                        loc,
                        launch_res,
                        &ide_name,
                        format!("未定位到 {hint_name} 的源码（请确认关联目录正确）"),
                        cx,
                    );
                }
            });
        })
        .detach();
    }

    pub fn jump_to_class_definition(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(node) = self.selected_node().map(NodeRef::to_source_info) else {
            return;
        };
        if !self.has_valid_source_root() {
            self.set_status(
                StatusLevel::Warn,
                "未关联有效源码目录，无法跳转代码；可在顶部页面条右侧「关联源码目录…」中按需关联",
            );
            self.notify_panels(PanelMask::STATUS, cx);
            return;
        }

        let target_fqcn = if !is_framework_class(&node.class_name) {
            Some(node.class_name.clone())
        } else {
            self.selected_owner_page()
                .map(|(_, fqcn)| fqcn)
                .or_else(|| self.selected_window_fqcn())
        };

        let Some(fqcn) = target_fqcn else {
            self.set_status(
                StatusLevel::Warn,
                "当前选中节点为系统控件，无对应项目类定义",
            );
            self.notify_panels(PanelMask::STATUS, cx);
            return;
        };
        self.jump_to_fqcn(&fqcn, "Class", window, cx);
    }

    fn apply_jump_result(
        &mut self,
        loc: Option<SourceLocation>,
        launch_res: Option<std::io::Result<()>>,
        ide_name: &str,
        not_found_msg: String,
        cx: &mut Context<Self>,
    ) {
        let Some(loc) = loc else {
            self.set_status(StatusLevel::Warn, not_found_msg);
            self.notify_panels(PanelMask::STATUS, cx);
            return;
        };
        match launch_res {
            None => {
                self.set_status(
                    StatusLevel::Warn,
                    format!(
                        "尚未选择跳转 IDE，请点击顶部 IDE 按钮选择（定位路径: {}:{}）",
                        loc.path.display(),
                        loc.line
                    ),
                );
            }
            Some(Ok(())) => {
                self.set_status(
                    StatusLevel::Success,
                    format!(
                        "已唤起 {ide_name} → {}:{} ({})",
                        loc.path.file_name().unwrap_or_default().to_string_lossy(),
                        loc.line,
                        loc.reason
                    ),
                );
            }
            Some(Err(e)) => {
                self.set_status(
                    StatusLevel::Error,
                    format!(
                        "唤起 IDE 失败: {e}（定位路径: {}:{}）",
                        loc.path.display(),
                        loc.line
                    ),
                );
            }
        }
        self.notify_panels(PanelMask::STATUS, cx);
    }
}

fn is_placeholder_fragment(fqcn: &str) -> bool {
    let short = fqcn.rsplit('.').next().unwrap_or(fqcn);
    short.contains("NavHostFragment")
        || short.contains("SupportRequestManagerFragment")
        || short.contains("ReportFragment")
}

pub(crate) fn collect_page_badges(snap: &Snapshot) -> Vec<PageBadge> {
    let mut badges = Vec::new();
    let mut seen = HashSet::new();
    let mut frag_badges = Vec::new();

    for win in &snap.windows {
        let Some(root) = snap.window_root(win) else {
            continue;
        };
        if !root.visible() {
            continue;
        }
        let kind = window_kind_label(win.kind);
        let fqcn = normalize_fqcn(snap.window_title(win));
        if !fqcn.contains('.') || fqcn.contains(':') {
            collect_fragment_badges(root, &mut seen, &mut frag_badges);
            continue;
        }
        let short_name = fqcn.rsplit('.').next().unwrap_or(&fqcn).to_string();
        if seen.insert((kind, fqcn.clone())) {
            badges.push(PageBadge {
                kind,
                fqcn,
                short_name,
            });
        }
        collect_fragment_badges(root, &mut seen, &mut frag_badges);
    }

    let has_concrete_frag = frag_badges
        .iter()
        .any(|b| !is_placeholder_fragment(&b.fqcn));
    for b in frag_badges {
        if has_concrete_frag && is_placeholder_fragment(&b.fqcn) {
            continue;
        }
        badges.push(b);
    }
    badges
}

fn collect_fragment_badges(
    node: NodeRef<'_>,
    seen: &mut HashSet<(&'static str, String)>,
    out: &mut Vec<PageBadge>,
) {
    if !node.visible() {
        return;
    }
    if let Some(frag) = node.fragment_name()
        && !is_placeholder_fragment(frag)
        && seen.insert(("Fragment", frag.to_string()))
    {
        let short_name = frag.rsplit('.').next().unwrap_or(frag).to_string();
        out.push(PageBadge {
            kind: "Fragment",
            fqcn: frag.to_string(),
            short_name,
        });
    }
    for c in node.children() {
        collect_fragment_badges(c, seen, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_protocol::{NO_IDX, NodeBuildInput, NodeKind, Rect, SnapshotBuilder, WindowKind};

    fn make_node_in<'a>(id: u64, visible: bool, frag: Option<&'a str>) -> NodeBuildInput<'a> {
        NodeBuildInput {
            node_id: id,
            kind: NodeKind::XmlView,
            class_name: "android.widget.FrameLayout",
            simple_name: "FrameLayout",
            res_id_name: None,
            source_layout_res: None,
            fragment_name: frag,
            compose_source: None,
            text_preview: None,
            content_desc: None,
            transparent_bg: false,
            bounds: Rect::default(),
            visible,
        }
    }

    #[test]
    fn hides_plumbing_fragments_and_normalizes_relative_activity_names() {
        let mut b = SnapshotBuilder::new("com.example", 100, 1080, 2400, 3.0);
        let w = b.begin_window(
            1,
            WindowKind::Activity,
            "com.example/.MainActivity",
            Rect::default(),
        );
        let root = b.push_node(w, NO_IDX, 0, make_node_in(1, true, None), Vec::new());
        let nav = b.push_node(
            w,
            root,
            1,
            make_node_in(
                2,
                true,
                Some("androidx.navigation.fragment.NavHostFragment"),
            ),
            Vec::new(),
        );
        let home = b.push_node(
            w,
            nav,
            2,
            make_node_in(3, true, Some("com.example.ui.HomeFragment")),
            Vec::new(),
        );
        b.finish_node(home);
        let glide = b.push_node(
            w,
            nav,
            2,
            make_node_in(
                5,
                true,
                Some("com.bumptech.glide.manager.SupportRequestManagerFragment"),
            ),
            Vec::new(),
        );
        b.finish_node(glide);
        let hidden = b.push_node(
            w,
            nav,
            2,
            make_node_in(4, false, Some("com.example.ui.HiddenFragment")),
            Vec::new(),
        );
        b.finish_node(hidden);
        b.finish_node(nav);
        b.finish_node(root);
        b.end_window(w);
        let snap = b.build();

        let badges = collect_page_badges(&snap);
        assert_eq!(
            badges,
            vec![
                PageBadge {
                    kind: "Activity",
                    fqcn: "com.example.MainActivity".into(),
                    short_name: "MainActivity".into(),
                },
                PageBadge {
                    kind: "Fragment",
                    fqcn: "com.example.ui.HomeFragment".into(),
                    short_name: "HomeFragment".into(),
                },
            ]
        );
    }

    #[test]
    fn source_root_cache_avoids_render_stat_and_rejects_stale_async_checks() {
        let dir = std::env::temp_dir().join(format!("aui_src_cache_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);

        let mut cache = SourceRootValidityCache::default();
        assert_eq!(cache.status_for(None), SourceRootStatus::Unconfigured);
        assert_eq!(cache.status_for(Some(&dir)), SourceRootStatus::Checking);

        let (p1, g1) = cache.begin_check(Some(&dir), false).expect("starts check");
        assert_eq!(p1, dir);
        assert!(cache.apply_check_result(g1, &dir, true));
        assert_eq!(cache.status_for(Some(&dir)), SourceRootStatus::Valid);
        assert!(cache.begin_check(Some(&dir), false).is_none());

        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(cache.status_for(Some(&dir)), SourceRootStatus::Valid);

        let (_, g2) = cache.begin_check(Some(&dir), true).expect("forced check");
        assert!(!cache.apply_check_result(g1, &dir, true));
        assert!(cache.apply_check_result(g2, &dir, dir.is_dir()));
        assert_eq!(cache.status_for(Some(&dir)), SourceRootStatus::Missing);

        cache.clear();
        assert_eq!(cache.status_for(None), SourceRootStatus::Unconfigured);
    }
}
