use super::{InspectorApp, PageBadge};
use gpui::{Context, PathPromptOptions, Window};
use inspector_protocol::{Snapshot, UiNode, WindowKind};
use inspector_source::{SourceLocation, open_in_ide, resolve_class_fqcn, resolve_node_source};
use std::collections::HashSet;
use std::path::PathBuf;

impl InspectorApp {
    pub fn current_package_name(&self) -> Option<String> {
        if let Some(snap) = &self.snapshot {
            return Some(snap.package_name.clone());
        }
        self.selected_process_idx
            .and_then(|i| self.processes.get(i))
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
            && let Some(p) = self.source_config.package_roots.get(&pkg)
        {
            return Some(p.clone());
        }
        None
    }

    pub fn save_source_config(&self) {
        if let Some(path) = &self.config_path {
            let _ = self.source_config.save_to(path);
        }
    }

    pub fn pick_project_root(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
                    if let Some(pkg) = this.current_package_name() {
                        this.source_config
                            .package_roots
                            .insert(pkg.clone(), dir.clone());
                        this.save_source_config();
                        this.status_text = format!("已为 {pkg} 关联源码目录: {}", dir.display());
                    } else {
                        this.status_text = "请先选择一个 Debug App 再关联源码目录".into();
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn clear_project_root(&mut self, cx: &mut Context<Self>) {
        if let Some(pkg) = self.current_package_name() {
            self.source_config.package_roots.remove(&pkg);
            self.save_source_config();
            self.status_text = format!("已清除 {pkg} 的源码目录关联");
            cx.notify();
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
                    this.source_config.ide_path = Some(ide_path);
                    this.save_source_config();
                    this.status_text = format!(
                        "代码跳转 IDE 已设为 {}",
                        this.source_config.ide_display_name()
                    );
                    cx.notify();
                });
            }
        })
        .detach();
    }

    pub fn current_page_badges(&self) -> Vec<PageBadge> {
        self.snapshot
            .as_ref()
            .map(collect_page_badges)
            .unwrap_or_default()
    }

    pub fn selected_owner_page(&self) -> Option<(String, String)> {
        let id = self.selected_node_id?;
        let snap = self.snapshot.as_ref()?;
        // Prefer nearest enclosing Fragment; fall back to enclosing Window (Activity/Dialog/PopupWindow)
        for anc_id in std::iter::once(id).chain(snap.ancestor_ids(id)) {
            if let Some(n) = snap.find_node(anc_id)
                && let Some(frag) = &n.fragment_name
            {
                return Some(("Fragment".into(), frag.clone()));
            }
        }
        snap.windows
            .iter()
            .find(|w| w.root.find_node(id).is_some())
            .map(|w| {
                let kind = window_kind_label(w.kind);
                let fqcn = w.title.rsplit('/').next().unwrap_or(&w.title).to_string();
                (kind.into(), fqcn)
            })
    }

    pub fn jump_to_fqcn(&mut self, fqcn: &str, label: &str, cx: &mut Context<Self>) {
        let Some(root) = self.current_project_root() else {
            self.status_text = "请先在顶部输入并关联当前 App 的本地 Android 源码目录".into();
            cx.notify();
            return;
        };
        let clean = fqcn.rsplit('/').next().unwrap_or(fqcn);
        let Some(loc) = resolve_class_fqcn(&root, clean, label) else {
            self.status_text = format!("未在 {} 下找到 {label} 类 {clean}", root.display());
            cx.notify();
            return;
        };
        self.launch_ide_at(&loc, cx);
    }

    pub fn selected_window_title(&self) -> Option<String> {
        let id = self.selected_node_id?;
        let snap = self.snapshot.as_ref()?;
        snap.windows
            .iter()
            .find(|w| w.root.find_node(id).is_some())
            .map(|w| w.title.clone())
    }

    pub fn jump_to_code(&mut self, cx: &mut Context<Self>) {
        let Some(node) = self.selected_node().cloned() else {
            return;
        };
        let Some(root) = self.current_project_root() else {
            self.status_text = "请先在顶部输入并关联当前 App 的本地 Android 源码目录".into();
            cx.notify();
            return;
        };

        let loc = resolve_node_source(&root, &node).or_else(|| {
            self.selected_window_title()
                .and_then(|title| resolve_class_fqcn(&root, &title, "Window"))
        });

        let Some(loc) = loc else {
            self.status_text = format!(
                "未在 {} 下定位到 {} 的源码（请确认关联目录正确）",
                root.display(),
                node.res_id_name.as_deref().unwrap_or(&node.simple_name)
            );
            cx.notify();
            return;
        };

        self.launch_ide_at(&loc, cx);
    }

    pub fn jump_to_class_definition(&mut self, cx: &mut Context<Self>) {
        let Some(node) = self.selected_node().cloned() else {
            return;
        };
        let Some(root) = self.current_project_root() else {
            self.status_text = "请先在顶部输入并关联当前 App 的本地 Android 源码目录".into();
            cx.notify();
            return;
        };

        let target_fqcn = node
            .fragment_name
            .clone()
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let c = &node.class_name;
                if !c.starts_with("android.")
                    && !c.starts_with("androidx.")
                    && !c.starts_with("com.android.")
                    && !c.starts_with("com.google.android.material.")
                {
                    Some(c.clone())
                } else {
                    None
                }
            })
            .or_else(|| self.selected_window_title());

        let Some(fqcn) = target_fqcn else {
            self.status_text = "当前选中节点为系统控件，无对应项目类定义".into();
            cx.notify();
            return;
        };

        let Some(loc) = resolve_class_fqcn(&root, &fqcn, "Class") else {
            self.status_text = format!("未在 {} 下找到类 {fqcn}", root.display());
            cx.notify();
            return;
        };

        self.launch_ide_at(&loc, cx);
    }

    fn launch_ide_at(&mut self, loc: &SourceLocation, cx: &mut Context<Self>) {
        let Some(ide_path) = self.source_config.ide_path.clone() else {
            self.status_text = format!(
                "尚未选择跳转 IDE，请点击顶部 IDE 按钮选择应用（定位路径: {}:{}）",
                loc.path.display(),
                loc.line
            );
            cx.notify();
            return;
        };
        match open_in_ide(&ide_path, loc) {
            Ok(()) => {
                self.status_text = format!(
                    "已唤起 {} 定位 → {}:{} ({})",
                    self.source_config.ide_display_name(),
                    loc.path.file_name().unwrap_or_default().to_string_lossy(),
                    loc.line,
                    loc.reason
                );
            }
            Err(e) => {
                self.status_text = format!(
                    "唤起 IDE 失败: {e}（定位路径: {}:{}）",
                    loc.path.display(),
                    loc.line
                );
            }
        }
        cx.notify();
    }
}

fn window_kind_label(kind: WindowKind) -> &'static str {
    match kind {
        WindowKind::Activity => "Activity",
        WindowKind::Dialog => "Dialog",
        WindowKind::PopupWindow => "PopupWindow",
        WindowKind::Toast => "Toast",
        WindowKind::Other => "Window",
    }
}

fn collect_page_badges(snap: &Snapshot) -> Vec<PageBadge> {
    let mut badges = Vec::new();
    let mut seen = HashSet::new();
    let mut frag_badges = Vec::new();

    for win in &snap.windows {
        if !win.root.visible {
            continue;
        }
        let kind = window_kind_label(win.kind);
        let fqcn = win
            .title
            .rsplit('/')
            .next()
            .unwrap_or(&win.title)
            .to_string();
        let short_name = fqcn.rsplit('.').next().unwrap_or(&fqcn).to_string();
        if seen.insert((kind, fqcn.clone())) {
            badges.push(PageBadge {
                kind,
                fqcn,
                short_name,
            });
        }
        collect_fragment_badges(&win.root, &mut seen, &mut frag_badges);
    }

    // Hide pure NavHostFragment plumbing wrapper when concrete visible page Fragments exist
    let has_concrete_frag = frag_badges
        .iter()
        .any(|b| !b.short_name.contains("NavHostFragment"));
    for b in frag_badges {
        if has_concrete_frag && b.short_name.contains("NavHostFragment") {
            continue;
        }
        badges.push(b);
    }
    badges
}

fn collect_fragment_badges(
    node: &UiNode,
    seen: &mut HashSet<(&'static str, String)>,
    out: &mut Vec<PageBadge>,
) {
    if !node.visible {
        return;
    }
    if let Some(frag) = &node.fragment_name
        && seen.insert(("Fragment", frag.clone()))
    {
        let short_name = frag.rsplit('.').next().unwrap_or(frag).to_string();
        out.push(PageBadge {
            kind: "Fragment",
            fqcn: frag.clone(),
            short_name,
        });
    }
    for c in &node.children {
        collect_fragment_badges(c, seen, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use inspector_protocol::{NodeKind, Rect, WindowNode};

    fn make_node(id: u64, visible: bool, frag: Option<&str>, children: Vec<UiNode>) -> UiNode {
        UiNode {
            node_id: id,
            kind: NodeKind::XmlView,
            class_name: "android.widget.FrameLayout".into(),
            simple_name: "FrameLayout".into(),
            res_id_name: None,
            source_layout_res: None,
            fragment_name: frag.map(str::to_string),
            compose_source: None,
            text_preview: None,
            bounds: Rect::default(),
            visible,
            properties: Vec::new(),
            children,
        }
    }

    #[test]
    fn hides_nav_host_fragment_when_concrete_fragment_visible() {
        let home_frag = make_node(3, true, Some("com.example.ui.HomeFragment"), vec![]);
        let hidden_frag = make_node(4, false, Some("com.example.ui.HiddenFragment"), vec![]);
        let nav_host = make_node(
            2,
            true,
            Some("androidx.navigation.fragment.NavHostFragment"),
            vec![home_frag, hidden_frag],
        );
        let root = make_node(1, true, None, vec![nav_host]);

        let snap = Snapshot {
            package_name: "com.example".into(),
            pid: 100,
            screen_width: 1080,
            screen_height: 2400,
            density: 3.0,
            read_only_mode: false,
            windows: vec![WindowNode {
                window_id: 1,
                title: "com.example/com.example.MainActivity".into(),
                kind: WindowKind::Activity,
                bounds: Rect::default(),
                root,
            }],
        };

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
}
