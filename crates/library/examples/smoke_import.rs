use std::env;
use std::path::PathBuf;

use library::LibraryManager;

fn main() {
    let input = env::args()
        .nth(1)
        .map(PathBuf::from)
        .expect("usage: smoke_import <media_path> [export_dir]");
    let export_dir = env::args().nth(2).map(PathBuf::from);

    let mut mgr = LibraryManager::open_default().expect("open default library");
    let item = mgr.import_path(&input).expect("import media");
    let id = item.id.clone();
    println!("imported id={id} title={} style={:?} detail={:?}", item.title, item.style, item.detail);
    println!("thumb_ascii={}", item.thumb_ascii_path.display());
    println!("library_json={}", mgr.library_json_path().display());

    let exported = mgr
        .export_ascii_png(&id, export_dir.as_deref())
        .expect("export ascii png");
    println!("exported={}", exported.display());
}
