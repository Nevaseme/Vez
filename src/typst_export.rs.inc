                            .when(is_local && !is_remote && !is_collab && !is_dir && ui::vez_i18n::option("context-export")
                                && file_name.extension().is_some_and(|v|v.eq_ignore_ascii_case("typ")), |menu| {
                                let path=worktree.absolutize(&entry.path);
                                let workspace=self.workspace.clone();
                                menu.entry(ui::vez_i18n::label("Export saved file as PDF…"),None,move |win,cx| {
                                    if let Some(export)=cx.try_global::<VezExport>().map(|v|v.0) {
                                        workspace.update(cx,|ws,cx| export(path.clone(),ws,win,cx)).ok();
                                    }
                                })
                            })
