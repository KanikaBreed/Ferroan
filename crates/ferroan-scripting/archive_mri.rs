/// Combine static archives with `ar -M` without putting a path through the
/// MRI tokenizer. Member names are `in{n}.a` inside `out/mri-in`, so a target
/// directory that contains a space is only a `current_dir`, never a token.
fn combine_mri(out: &Path, combined: &Path, libs: &[PathBuf]) -> Result<(), String> {
    let name = combined
        .file_name()
        .and_then(|file| file.to_str())
        .filter(|file| !file.is_empty() && !file.contains(' ') && !file.contains('\n'))
        .ok_or_else(|| "combined archive name is empty or contains a space".to_owned())?;
    if combined.parent() != Some(out) {
        return Err("combined archive is not in the build directory".to_owned());
    }
    let scratch = out.join("mri-in");
    if scratch.exists() {
        fs::remove_dir_all(&scratch)
            .map_err(|error| format!("could not clear {}: {error}", scratch.display()))?;
    }
    fs::create_dir_all(&scratch)
        .map_err(|error| format!("could not create {}: {error}", scratch.display()))?;
    for (index, lib) in libs.iter().enumerate() {
        link_member(lib, &scratch.join(format!("in{index}.a")))?;
    }
    let mut script = format!("CREATE ../{name}\n");
    for index in 0..libs.len() {
        script.push_str(&format!("ADDLIB in{index}.a\n"));
    }
    script.push_str("SAVE\nEND\n");
    let path = scratch.join("ferroan_slua.mri");
    fs::write(&path, script)
        .map_err(|error| format!("could not write the archive script: {error}"))?;
    let file = fs::File::open(&path)
        .map_err(|error| format!("could not read the archive script: {error}"))?;
    let status = Command::new("ar")
        .arg("-M")
        .current_dir(&scratch)
        .stdin(file)
        .status()
        .map_err(|error| format!("could not run ar: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("ar -M exited {status}"))
    }
}

fn link_member(from: &Path, to: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(from, to)
            .map_err(|error| format!("could not link {}: {error}", from.display()))
    }
    #[cfg(windows)]
    {
        match std::os::windows::fs::symlink_file(from, to) {
            Ok(()) => Ok(()),
            Err(_) => fs::copy(from, to)
                .map(|_| ())
                .map_err(|error| format!("could not copy {}: {error}", from.display())),
        }
    }
}
