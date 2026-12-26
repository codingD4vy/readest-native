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
    "AlertInfo" "BiPencil" "BsPencilSquare" "BsTranslate" "CgColorPicker" "Context" "FaCheck" "FaChevronDown"
    "FaHeadphones" "FaSearch" "FaTimes" "FiBookOpen" "FiChevronDown" "FiChevronLeft" "FiChevronUp" "FiCopy" "FiImage"
    "FiLink" "FiMinus" "FiPlus" "FiSearch" "FiShare" "HiOutlineFolder" "HiOutlineFolderAdd" "HiOutlineFolderRemove"
    "HighlighterBody" "HighlighterTip" "IoAccessibilityOutline" "IoAdd" "IoBook" "IoBookmark" "IoCaretBack"
    "IoCaretForward" "IoCheckmarkCircle" "IoChevronBack" "IoChevronDown" "IoChevronForward" "IoClose" "IoCopyOutline"
    "IoDownloadOutline" "IoEllipsisVertical" "IoExpand" "IoFileTray" "IoFilter" "IoGridOutline" "IoHome" "IoIosBuild"
    "IoIosList" "IoLinkOutline" "IoListOutline" "IoLocation" "IoLockClosed" "IoMdArrowBack" "IoMdCloseCircle"
    "IoMdCloseCircleOutline" "IoMdExpand" "IoPause" "IoPhoneLandscapeOutline" "IoPhonePortraitOutline" "IoPlay"
    "IoPlayCircle" "IoPlaySkipBack" "IoPlaySkipForward" "IoPricetag" "IoRemove" "IoSettingsSharp" "IoShareOutline"
    "IoShareSocialOutline" "IoSync" "IoText" "IoVolumeHigh" "IoVolumeMediumOutline" "LiaCloudDownloadAltSolid"
    "LiaCloudUploadAltSolid" "LiaHandPointerSolid" "LiaInfoCircleSolid" "LuBookA" "LuBookPlus" "LuFolderPlus"
    "LuLibrary" "LuSparkles" "LuTrash2" "MdAdd" "MdAlarm" "MdArrowBack" "MdArrowBackIosNew" "MdArrowDropDown"
    "MdArrowUpward" "MdBookmarkBorder" "MdCalendarMonth" "MdCallMerge" "MdCheck" "MdCheckCircle"
    "MdCheckCircleOutline" "MdChecklist" "MdChevronLeft" "MdChevronRight" "MdClose" "MdCloudDownload" "MdCloudSync"
    "MdCloudUpload" "MdCollectionsBookmark" "MdComment" "MdContentCopy" "MdContrast" "MdDataObject" "MdDelete"
    "MdDeleteOutline" "MdDragIndicator" "MdEdit" "MdError" "MdExpandLess" "MdExpandMore" "MdFavorite"
    "MdFavoriteBorder" "MdFilterList" "MdFormatBold" "MdFormatListBulleted" "MdFormatUnderlined" "MdHeadphones"
    "MdHistory" "MdInfo" "MdInfoOutline" "MdKeyboardArrowLeft" "MdKeyboardArrowRight" "MdKeyboardDoubleArrowLeft"
    "MdKeyboardDoubleArrowRight" "MdLabelOff" "MdLabelOutline" "MdContentPaste" "MdRssFeed" "MdFolderOpen" "MdLanguage" "MdLibraryBooks" "MdLock" "MdLockOpen"
    "MdManageSearch" "MdMenu" "MdMenuBook" "MdNewLabel" "MdNightlightRound" "MdOpenInNew" "MdOutlineArrowOutward"
    "MdOutlineAutoMode" "MdOutlineCancel" "MdOutlineCheck" "MdOutlineCloudDownload" "MdOutlineCloudUpload"
    "MdOutlineDarkMode" "MdOutlineDelete" "MdOutlineDragIndicator" "MdOutlineEdit" "MdOutlineHeadphones"
    "MdOutlineInfo" "MdOutlineLightMode" "MdOutlineMenu" "MdOutlinePause" "MdOutlinePushPin" "MdOutlineScreenRotation"
    "MdOutlineSearch" "MdOutlineSensors" "MdOutlineTextRotationNone" "MdPauseCircleFilled" "MdPlayArrow"
    "MdPlayCircleFilled" "MdPodcasts" "MdPushPin" "MdQrCode2" "MdRefresh" "MdRemove" "MdRestartAlt" "MdSearch"
    "MdSettings" "MdSkipNext" "MdSkipPrevious" "MdSort" "MdStop" "MdSync" "MdSyncProblem" "MdTaskAlt" "MdTextDecrease"
    "MdTextIncrease" "MdVolumeUp" "MdWarning" "MdZoomIn" "MdZoomOut" "MenuArrow" "PiBookmarkSimple" "PiBooks"
    "PiCardsThree" "PiCaretDown" "PiChartBar" "PiDotsThreeCircle" "PiDotsThreeVerticalBold" "PiExport" "PiFileCsv"
    "PiGear" "PiHighlighter" "PiHighlighterFill" "PiMagnifyingGlass" "PiMoon" "PiNotePencil" "PiPencilSimpleLine"
    "PiPlus" "PiRobot" "PiScribbleLoop" "PiSelectionAll" "PiSelectionAllFill" "PiSparkle" "PiSpeakerHigh" "PiSpinner"
    "PiSun" "PiTranslate" "PiUserCircle" "PiUserCircleCheck" "PiX" "RiArrowDownLine" "RiArrowGoBackLine"
    "RiArrowGoForwardLine" "RiArrowLeftDoubleLine" "RiArrowLeftSLine" "RiArrowRightDoubleLine" "RiArrowRightSLine"
    "RiBook3Line" "RiBookOpenLine" "RiBookReadLine" "RiBookmark3Line" "RiBookmarkFill" "RiBookmarkLine"
    "RiCheckboxCircleFill" "RiCloseLine" "RiDashboardLine" "RiDatabase2Line" "RiDeleteBin7Line" "RiDeleteBinLine"
    "RiDiscordLine" "RiDownloadCloud2Line" "RiEditLine" "RiEraserLine" "RiErrorWarningFill" "RiFolderOpenLine"
    "RiFontFamily" "RiFontSize" "RiListSettingsLine" "RiLoader2Line" "RiMarkPenLine" "RiMarkdownLine" "RiPencilLine"
    "RiQuillPenLine" "RiRssLine" "RiSave3Line" "RiShareLine" "RiSparkling2Line" "RiTranslate2" "RiUploadCloud2Line"
    "RiVoiceAiFill" "RxLineHeight" "RxSlider" "SiDuckduckgo" "SiGoogle" "TbArrowAutofitHeight" "TbArrowAutofitWidth"
    "TbArrowBarToRight" "TbBoxMargin" "TbBrandBing" "TbCarouselHorizontal" "TbCarouselVertical" "TbColumns1"
    "TbColumns2" "TbLayoutSidebar" "TbLayoutSidebarFilled" "TbSunMoon" "TbTextDirectionRtl" "TreeItem" "Triangle" "VscLibrary"
    "VscSymbolColor" "WinClose" "WinMax" "WinMin" "WinRestore"
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(icon(path).map(Cow::Borrowed))
    }

    fn list(&self, _: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Vec::new())
    }
}

const LIGHT: &[u8] = include_bytes!("../assets/fonts/Inter-Light.ttf");
const REGULAR: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.ttf");
const SEMI_BOLD: &[u8] = include_bytes!("../assets/fonts/Inter-SemiBold.ttf");
const BOLD: &[u8] = include_bytes!("../assets/fonts/Inter-Bold.ttf");

pub fn add_fonts(cx: &App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(LIGHT),
        Cow::Borrowed(REGULAR),
        Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Medium.ttf")),
        Cow::Borrowed(SEMI_BOLD),
        Cow::Borrowed(BOLD),
        Cow::Borrowed(include_bytes!("../assets/fonts/BitterCover.ttf")),
    ];
    // What the core paints of the interface, where a page turns.
    cx.background_executor().spawn(async { [LIGHT, REGULAR, SEMI_BOLD, BOLD].map(readest_core::fonts::give) }).detach();
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        eprintln!("The app's fonts can't be used: {e}");
    }
}
