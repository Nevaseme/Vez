                            let typst_prefix = (selection_is_empty && !needs_extra_newline
                                && multi_buffer.as_singleton().is_some_and(|b|b.read(cx).file()
                                    .and_then(|f|f.as_local()).is_some_and(|f|f.abs_path(cx).extension().is_some_and(|x|x.eq_ignore_ascii_case("typ")))))
                                .then(||buffer.buffer_line_for_row(MultiBufferRow(start_point.row))).flatten()
                                .and_then(|(snapshot, range)| {
                                    if range.end.column>8192 {return None}
                                    let line=snapshot.chars_for_range(range).collect::<String>();
                                    let prefix=ui::vez_i18n::newline_prefix(&line,ui::vez_i18n::option("comments"),ui::vez_i18n::option("lists"))?;
                                    let after=line.len()-line.trim_start().len()+prefix.len();
                                    if (start_point.column as usize)<after{return None}
                                    Some((prefix, line[after..].trim().is_empty() && start_point.column as usize == line.len()))
                                });
                            if let Some((prefix,empty))=typst_prefix {
                                if empty {newline_config=NewlineConfig::ClearCurrentLine;}
                                else {delimiter=Some(Arc::<str>::from(prefix));}
                            } else
