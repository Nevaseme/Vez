    fn handle_drop(
        &self,
        pane: &workspace::pane::Pane,
        dropped: &dyn std::any::Any,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        // Let the regular open handler own PDF files and mixed drops.
        if !ui::vez_i18n::option("drop") {return false;}
        let Some(project) = self.project() else {return false};
        let project=project.read(cx);
        let Some(buffer)=self.buffer().read(cx).as_singleton() else{return false};
        let Some(file)=buffer.read(cx).file() else{return false};
        if !project.is_local() || self.read_only(cx){
            return false;
        }
        let Some(local)=file.as_local() else{return false};
        let current=local.abs_path(cx);
        if !current.extension().is_some_and(|e|e.eq_ignore_ascii_case("typ")){return false;}
        let Some(base)=current.parent() else{return false};
        let paths=if let Some(files)=dropped.downcast_ref::<gpui::ExternalPaths>(){
            files.paths().to_vec()
        }else if let Some(id)=dropped.downcast_ref::<project::ProjectEntryId>(){
            let Some(path)=project.path_for_entry(*id,cx).and_then(|p|project.absolute_path(&p,cx)) else{return false};
            vec![path]
        }else{return false;};
        if paths.is_empty() || paths.len()>32{return false;}
        let mut snippets=Vec::new();
        for path in paths{
            let Some(target)=project.find_project_path(&path,cx) else{return false};
            if target.worktree_id!=file.worktree_id(cx){return false;}
            let mut dir=base;
            let mut prefix=String::new();
            while !path.starts_with(dir){
                let Some(parent)=dir.parent() else{return false};
                dir=parent;
                prefix.push_str("../");
            }
            let Ok(tail)=path.strip_prefix(dir) else{return false};
            let name=prefix+&tail.to_string_lossy().replace('\\',"/");
            let literal=serde_json::Value::String(name).to_string();
            let ext=path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
            snippets.push(match ext.as_str(){
                "png"|"jpeg"|"jpg"|"gif"|"webp"|"svg"=>format!("#image({literal})"),
                "bib"=>format!("#bibliography({literal})"),
                "csv"|"json"|"yaml"|"toml"=>format!("#{ext}({literal})"),
                _=>return false
            });
        }
        let Some(editor)=pane.active_item().and_then(|i|i.downcast::<Editor>()) else{return false};
        let version=buffer.read(cx).version();
        window.defer(cx,move|win,cx|{
            editor.update(cx,|ed,cx|{
                if ed.buffer().read(cx).as_singleton().as_ref()==Some(&buffer) && buffer.read(cx).version()==version && !ed.read_only(cx){
                    ed.insert(&snippets.join("\n"),win,cx);
                }
            });
        });
        true
    }
