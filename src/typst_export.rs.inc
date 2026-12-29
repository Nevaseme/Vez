                            .when_some(vez_export_path, |menu, path| {
                                let workspace = self.workspace.clone();
                                menu.entry(
                                    ui::vez_i18n::label("Export saved file as PDF…"),
                                    None,
                                    move |win, cx| {
                                        if let Some(export) = cx.try_global::<VezExport>().map(|v| v.0) {
                                            workspace.update(cx, |ws, cx| export(path.clone(), ws, win, cx)).ok();
                                        }
                                    },
                                )
                            })
