pub mod apply;
pub mod community;
pub mod error;
pub mod starters;
pub mod store;
pub mod types;
pub mod updates;
pub mod video_cli;

pub use apply::{
    apply_next_wallpaper, apply_wallpaper, build_daemon_args, build_plasma_evaluate_script,
    set_manual_paused, sync_runtime_settings, ApplyError,
};
pub use community::{
    build_share_issue_url, download_wallpaper_cached, ensure_cached_video_thumbnail,
    extract_categories, fetch_or_create_image_thumbnail, fetch_or_create_video_thumbnail,
    fetch_pack_wallpapers, load_cached_pack_tree, load_offline_packs, resolve_custom_github_repo,
    safe_cached_wallpaper_path, safe_community_thumb_path, save_custom_packs, sync_manifest,
    validate_github_web_url, CommunityError, CommunityPack, CommunityWallpaper,
};
pub use error::LibraryError;
pub use starters::ensure_starter_wallpapers;
pub use store::LibraryManager;
pub use types::{
    ActiveWallpaperState, DetailPreset, GpuBackend, LibraryItem, LibraryStore, ManualOverrides,
    MediaType, PlaylistConfig, PlaylistOrder, PlaylistSource, SymbolStyleDetailExt,
    LIBRARY_SCHEMA_VERSION,
};
pub use updates::{
    cached_available_update, check_for_updates_now, dismiss_update_tag, is_newer_version,
    needs_daily_update_check, validate_release_url, AvailableUpdate,
};

#[cfg(test)]
mod tests {
    use super::*;
    use core_render::{StylePreset, TransitionType};
    use image::{ImageBuffer, Rgba};
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "ascii_wall_lib_test_{}_{}_{}",
            std::process::id(),
            nanos,
            name
        ))
    }

    #[test]
    fn imports_persists_refreshes_and_exports_png() {
        let root = unique_temp_dir("roundtrip");
        let data_dir = root.join("data");
        let state_dir = root.join("state");
        let export_dir = root.join("exports");
        let src_img_path = root.join("sample_wall.png");
        let shader_path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../shaders/ascii.wgsl");

        std::fs::create_dir_all(&root).unwrap();
        let img = ImageBuffer::from_fn(320, 180, |x, y| {
            let r = ((x * 255) / 320) as u8;
            let g = ((y * 255) / 180) as u8;
            let b = if (x / 20 + y / 20) % 2 == 0 { 220 } else { 30 };
            Rgba([r, g, b, 255])
        });
        img.save(&src_img_path).unwrap();

        let mut mgr = LibraryManager::open_at(data_dir.clone(), state_dir.clone(), shader_path.clone())
            .expect("open temp library");
        let item_id = {
            let item = mgr.import_path(&src_img_path).expect("import png");
            assert_eq!(item.media_type, MediaType::Image);
            assert!(item.thumb_orig_path.exists());
            assert!(item.thumb_ascii_path.exists());
            assert!(item
                .thumb_poster_path
                .as_ref()
                .is_some_and(|p| p.exists()));
            assert_eq!(item.transition_type, TransitionType::AsciiCascade);
            assert_eq!(item.transition_duration_ms, 1100);
            item.id.clone()
        };

        // Reload from disk to verify JSON schema persistence.
        let mut mgr2 = LibraryManager::open_at(data_dir, state_dir, shader_path)
            .expect("reopen persisted library");
        assert_eq!(mgr2.store.items.len(), 1);
        assert_eq!(mgr2.store.items[0].id, item_id);

        mgr2.store.items[0].style = StylePreset::Matrix;
        mgr2.store.items[0].transition_type = TransitionType::MatrixRain;
        mgr2.store.items[0].transition_duration_ms = 800;
        mgr2.refresh_ascii_thumbnail(&item_id)
            .expect("refresh ascii thumbnail");
        let poster = mgr2.ensure_poster(&item_id).expect("ensure poster");
        assert!(poster.exists());
        let nonce = mgr2.bump_transition_nonce().expect("bump nonce");
        assert_eq!(nonce, 1);

        let exported = mgr2
            .export_ascii_png(&item_id, Some(&export_dir))
            .expect("export ascii png");
        assert!(exported.exists());
        assert!(exported.file_name().unwrap().to_string_lossy().contains("_matrix.png"));

        let active_path = mgr2
            .save_active_state(&mgr2.store.items[0])
            .expect("save active.json");
        assert!(active_path.exists());

        mgr2.remove_item(&item_id).expect("remove item");
        assert!(mgr2.store.items.is_empty());

        let _ = std::fs::remove_dir_all(&root);
    }
}
