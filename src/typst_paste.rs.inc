            if ui::vez_i18n::option("paste")
                && self.project().is_some_and(|p|p.read(cx).is_local())
                && let Some(buffer) = self.buffer().read(cx).as_singleton()
                && let Some(file) = buffer.read(cx).file()
                && let Some(local) = file.as_local()
                && let path = local.abs_path(cx)
                && path.extension().is_some_and(|e|e.eq_ignore_ascii_case("typ"))
                && let Some(folder) = path.parent()
                && let Some(tree) = self.project().and_then(|p|p.read(cx).worktree_for_id(file.worktree_id(cx),cx)) {
                let root=tree.read(cx);
                let project = !root.is_single_file() && ui::vez_i18n::option("paste-project");
                let base=if project {root.abs_path().to_path_buf()} else {folder.to_path_buf()};
                let dir=ui::vez_i18n::image_folder();
                let extension=image.format.extension().to_string();
                let convert=cx.try_global::<crate::hover_popover::SheetPaste>().map(|h|h.1);
                let data=image.bytes.clone();
                let version=buffer.read(cx).version();
                let anchors=self.selections.newest_anchor().clone();
                let capture=buffer.clone();
                let save=cx.background_spawn(async move {
                    use std::io::Write as _;
                    let (data,extension)=if extension.eq_ignore_ascii_case("bmp") {
                        let png=convert.ok_or_else(||std::io::Error::other("No chart converter"))?;
                        (png(&data)?,String::from("png"))
                    } else {(data,extension)};
                    let mut dest=base.canonicalize()?;
                    for name in dir.split('/').filter(|p|!p.is_empty()) {
                        dest.push(name);
                        match std::fs::create_dir(&dest) {
                            Err(e) if e.kind()!=std::io::ErrorKind::AlreadyExists=>return Err(e),
                            _=>{}
                        }
                        if !dest.canonicalize()?.starts_with(base.canonicalize()?) {
                            return Err(std::io::Error::other("Image folder is outside the project"));
                        }
                    }
                    for n in 1..=10000 {
                        let name=format!("image-{n}.{extension}");
                        let target=dest.join(&name);
                        match std::fs::OpenOptions::new().write(true).create_new(true).open(&target) {
                            Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists=>continue,
                            file=>{
                                let mut file=file?;
                                if let Err(e)=file.write_all(&data) {
                                    drop(file);
                                    let _=std::fs::remove_file(target);
                                    return Err(e);
                                }
                                let relative=if dir.is_empty(){name}else{format!("{dir}/{name}")};
                                return Ok(format!("#image(\"{}{relative}\")",if project {"/"} else {""}));
                            }
                        }
                    }
                    Err(std::io::Error::other("No available image filename"))
                });
                cx.spawn_in(window,async move |editor,cx| {
                    let snippet=save.await?;
                    editor.update_in(cx, |ed,win,cx| {
                        if ed.buffer().read(cx).as_singleton().as_ref()==Some(&capture)
                            && capture.read(cx).version()==version && !ed.read_only(cx)
                            && ed.selections.newest_anchor().start==anchors.start
                            && ed.selections.newest_anchor().end==anchors.end {
                            ed.insert(&snippet,win,cx);
                        } else {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(snippet));
                        }
                    })?;
                    anyhow::Ok(())
                }).detach_and_log_err(cx);
                return;
            }
