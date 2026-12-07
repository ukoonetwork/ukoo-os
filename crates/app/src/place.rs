//! Where the app runs from on macOS: the Ukoo.app around its program, and whether macOS runs it from a place of its own.

use std::path::Path;

/// The app `program` (its Contents/MacOS/…) is inside, when there is one.
pub fn bundle_of(program: &Path) -> Option<&Path> {
    program
        .ancestors()
        .nth(3)
        .filter(|bundle| bundle.extension().is_some_and(|ext| ext == "app") && bundle.join("Contents/Info.plist").is_file())
}

/// Opened where it was downloaded, macOS runs a copy from a place it keeps to itself, which can't be changed.
pub fn translocated(bundle: &Path) -> bool {
    bundle.components().any(|part| part.as_os_str() == "AppTranslocation")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_inside_an_app_has_its_bundle_and_a_moved_one_is_told_apart() {
        let folder = std::env::temp_dir().join(format!("ukoo-place-test-{}", std::process::id()));
        let app = folder.join("AppTranslocation/1234/d/Ukoo.app");
        std::fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
        std::fs::write(app.join("Contents/Info.plist"), "").unwrap();
        let program = app.join("Contents/MacOS/ukoo-app");
        assert_eq!(bundle_of(&program), Some(app.as_path()));
        assert!(translocated(&app));
        assert!(!translocated(Path::new("/Applications/Ukoo.app")));
        assert_eq!(bundle_of(&folder.join("ukoo-app")), None, "a program outside any app has none");
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
