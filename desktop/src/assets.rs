//! What comes with the app: Readest's icons and its interface font.

use gpui::{App, AssetSource, SharedString};
use std::borrow::Cow;

pub struct Assets;

macro_rules! icons {
    ($($name:literal)*) => {
        fn icon(name: &str) -> Option<&'static [u8]> {
            match name {
                $($name => Some(include_bytes!(concat!("../assets/icons/", $name, ".svg"))),)*
                _ => None,
            }
        }
    };
}

icons! {
    "BiPencil" "BsPencilSquare" "FaCheck" "FaChevronDown" "FaSearch" "FiBookOpen" "FiChevronDown" "FiCopy" "FiMinus"
    "FiPlus" "FiSearch" "HiOutlineFolder" "HiOutlineFolderMinus" "HiOutlineFolderPlus" "IoAccessibilityOutline"
    "IoFileTray" "IoIosBuild" "IoIosList" "IoMdCloseCircle" "IoMdCloseCircleOutline" "IoMdExpand"
    "LiaCloudDownloadAltSolid" "LiaCloudUploadAltSolid" "LiaHandPointerSolid" "LiaInfoCircleSolid" "LuFolderPlus"
    "MdAdd" "MdArrowBack" "MdBookmarkBorder" "MdCheck" "MdCheckCircle" "MdCheckCircleOutline" "MdChevronLeft"
    "MdChevronRight" "MdClose" "MdCloudDownload" "MdCloudSync" "MdCloudUpload" "MdCollectionsBookmark" "MdComment"
    "MdContentCopy" "MdDelete" "MdEdit" "MdHeadphones" "MdHistory" "MdInfoOutline" "MdLibraryBooks" "MdMenu"
    "MdOpenInNew" "MdOutlineArrowOutward" "MdOutlineCancel" "MdOutlineCloudDownload" "MdOutlineCloudUpload"
    "MdOutlineDelete" "MdOutlineMenu" "MdOutlinePushPin" "MdPodcasts" "MdPushPin" "MdRefresh" "MdSync" "MdSyncProblem"
    "MdTaskAlt" "MdZoomIn" "MdZoomOut" "PiBooks" "PiDotsThreeCircle" "PiDotsThreeVerticalBold" "PiGear"
    "PiHighlighterFill" "PiMoon" "PiNotePencil" "PiPlus" "PiScribbleLoop" "PiSelectionAll" "PiSelectionAllFill"
    "PiSun" "PiUserCircle" "PiUserCircleCheck" "RiArrowGoBackLine" "RiArrowGoForwardLine" "RiArrowLeftDoubleLine"
    "RiArrowLeftSLine" "RiArrowRightDoubleLine" "RiArrowRightSLine" "RiBookmark3Line" "RiBookmarkFill"
    "RiBookmarkLine" "RiCloseLine" "RiDashboardLine" "RiDeleteBinLine" "RiEraserLine" "RiFontSize" "RiMarkPenLine"
    "RiPencilLine" "RiSave3Line" "TbArrowAutofitWidth" "TbCarouselVertical" "TbColumns1" "TbColumns2"
    "TbLayoutSidebar" "TbLayoutSidebarFilled" "TbSunMoon" "Triangle" "VscLibrary" "VscSymbolColor" "WinClose" "WinMax"
    "WinMin" "WinRestore"
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(icon(path).map(Cow::Borrowed))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

pub fn add_fonts(cx: &App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Light.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Inter-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Bold.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/BitterCover.ttf")),
    ];
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        eprintln!("The app's fonts can't be used: {e}");
    }
}
