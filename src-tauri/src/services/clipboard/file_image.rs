use super::{ClipboardData, MAX_CAPTURE_IMAGE_BYTES, MAX_CAPTURE_IMAGE_PIXELS};

fn is_image_file(path: &str) -> bool {
    std::path::Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "gif" | "png" | "jpg" | "jpeg" | "webp" | "bmp"
            )
        })
}

fn open_image_file(path: &str) -> Option<std::fs::File> {
    if !std::fs::metadata(path).ok()?.is_file() {
        return None;
    }
    let file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    (meta.is_file() && meta.len() > 0).then_some(file)
}

fn read_image_file(file: &std::fs::File) -> Option<(Vec<u8>, String)> {
    use std::io::Read;
    let meta = file.metadata().ok()?;
    if meta.len() > MAX_CAPTURE_IMAGE_BYTES as u64 {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_CAPTURE_IMAGE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > MAX_CAPTURE_IMAGE_BYTES {
        return None;
    }
    let extension = crate::database::image_extension_from_magic(&bytes)?.to_string();
    Some((bytes, extension))
}

pub(super) fn capture_file_selection(
    paths: Vec<String>,
    capture_files: bool,
    board: &objc2_app_kit::NSPasteboard,
    sequence: isize,
) -> Option<ClipboardData> {
    if let [path] = paths.as_slice() {
        if is_image_file(path) {
            let original = open_image_file(path);
            let image = original.as_ref().and_then(read_image_file).or_else(|| {
                crate::infrastructure::macos_api::clipboard::copied_file_image(
                    board,
                    sequence,
                    path,
                    |path| read_image_file(&open_image_file(path)?),
                    MAX_CAPTURE_IMAGE_BYTES,
                    MAX_CAPTURE_IMAGE_PIXELS,
                )
            });
            if let Some((bytes, extension)) = image {
                return Some(ClipboardData::Image { bytes, extension });
            }
            // Keep readable files outside our capture limits as references.
            if original.is_none() {
                return None;
            }
        }
    }
    capture_files.then_some(ClipboardData::Files(paths))
}

#[cfg(test)]
mod file_image_tests {
    use super::super::encode_clipboard_image_to_png;
    use super::*;
    use objc2::{rc::Retained, runtime::ProtocolObject};
    use objc2_app_kit::{NSBitmapImageRep, NSPasteboard, NSPasteboardItem, NSPasteboardWriting};
    use objc2_foundation::{NSArray, NSData, NSString};

    fn put_item(board: &NSPasteboard, item: Retained<NSPasteboardItem>) {
        board.clearContents();
        let object: Retained<ProtocolObject<dyn NSPasteboardWriting>> =
            ProtocolObject::from_retained(item);
        assert!(board.writeObjects(&NSArray::from_retained_slice(&[object])));
    }

    #[test]
    fn original_file_can_disappear_before_the_saved_image_is_previewed() {
        let root = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&root).unwrap();
        let path = root.join("temp image.jpg");
        let jpeg = image::DynamicImage::new_rgb8(4, 2);
        jpeg.save(&path).unwrap();
        let original = std::fs::read(&path).unwrap();
        let board = NSPasteboard::pasteboardWithUniqueName();
        let data = capture_file_selection(
            vec![path.to_str().unwrap().into()],
            true,
            &board,
            board.changeCount(),
        );
        std::fs::remove_file(path).unwrap();
        let Some(ClipboardData::Image { bytes, extension }) = data else {
            panic!("lost copied file")
        };
        assert_eq!(bytes, original);
        let file =
            crate::database::save_image_bytes_to_file_with_extension(&bytes, &root, &extension)
                .unwrap();
        assert_eq!(image::image_dimensions(file).unwrap(), (4, 2));
        std::fs::remove_dir_all(root).unwrap();
        unsafe {
            let _: () = objc2::msg_send![&*board, releaseGlobally];
        }
    }

    #[test]
    fn inaccessible_image_url_uses_the_same_copied_picture() {
        objc2::rc::autoreleasepool(|_| {
            let board = NSPasteboard::pasteboardWithUniqueName();
            let name = "/unavailable-chat-container/photo.jpg";
            let png = encode_clipboard_image_to_png(1, 1, &[1, 2, 3, 255]).unwrap();
            let item = NSPasteboardItem::new();
            item.setString_forType(
                &NSString::from_str(&format!("file://{name}")),
                &NSString::from_str("public.file-url"),
            );
            item.setData_forType(&NSData::with_bytes(&png), &NSString::from_str("public.png"));
            put_item(&board, item);
            let seq = board.changeCount();
            for files_enabled in [true, false] {
                let data = capture_file_selection(vec![name.into()], files_enabled, &board, seq);
                assert!(
                    matches!(data, Some(ClipboardData::Image { bytes, extension }) if bytes == png && extension == "png")
                );
            }
            assert!(capture_file_selection(vec![name.into()], false, &board, seq - 1).is_none());
            assert!(capture_file_selection(
                vec!["/unavailable-chat-container/report.pdf".into()],
                false,
                &board,
                seq
            )
            .is_none());
            assert!(matches!(
                capture_file_selection(vec![name.into(), name.into()], true, &board, seq),
                Some(ClipboardData::Files(_))
            ));
            let tiff_item = NSPasteboardItem::new();
            tiff_item.setString_forType(
                &NSString::from_str(&format!("file://{name}")),
                &NSString::from_str("public.file-url"),
            );
            let tiff = NSBitmapImageRep::imageRepWithData(&NSData::with_bytes(&png))
                .unwrap()
                .TIFFRepresentation()
                .unwrap();
            tiff_item.setData_forType(&tiff, &NSString::from_str("public.tiff"));
            put_item(&board, tiff_item);
            let Some(ClipboardData::Image { bytes, extension }) =
                capture_file_selection(vec![name.into()], true, &board, board.changeCount())
            else {
                panic!("lost TIFF representation");
            };
            assert_eq!(extension, "png");
            assert_eq!(
                image::load_from_memory(&bytes)
                    .unwrap()
                    .to_rgba8()
                    .into_raw(),
                [1, 2, 3, 255]
            );
            board.clearContents();
            board.setString_forType(
                &NSString::from_str(&format!("file://{name}")),
                &NSString::from_str("public.file-url"),
            );
            assert!(
                capture_file_selection(vec![name.into()], true, &board, board.changeCount())
                    .is_none()
            );
            unsafe {
                let _: () = objc2::msg_send![&*board, releaseGlobally];
            }
        });
    }
}
