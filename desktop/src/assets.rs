//! What comes with the app: Readest's icons and its interface font.

use crate::mods::mods;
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
    "LuLibrary" "LuRefreshCw" "LuScanSearch" "LuSparkles" "LuTrash2" "MdAdd" "MdAlarm" "MdArrowBack" "MdArrowBackIosNew" "MdArrowDropDown"
    "MdArrowUpward" "MdBookmarkBorder" "MdCalendarMonth" "MdCallMerge" "MdCheck" "MdCheckCircle"
    "MdCheckCircleOutline" "MdChecklist" "MdChevronLeft" "MdChevronRight" "MdClose" "MdCloudDownload" "MdCloudSync"
    "MdCloudUpload" "MdCollectionsBookmark" "MdComment" "MdContentCopy" "MdContrast" "MdDataObject" "MdDelete"
    "MdDeleteOutline" "MdDragIndicator" "MdEdit" "MdError" "MdExpandLess" "MdExpandMore" "MdFavorite"
    "MdFavoriteBorder" "MdFilterList" "MdFormatBold" "MdFormatListBulleted" "MdFormatUnderlined" "MdHeadphones"
    "MdHistory" "MdInfo" "MdInfoOutline" "MdKeyboardArrowLeft" "MdKeyboardArrowRight" "MdKeyboardDoubleArrowLeft"
    "MdKeyboardDoubleArrowRight" "MdLabelOff" "MdLabelOutline" "MdContentPaste" "MdRssFeed" "MdFolderOpen" "MdLanguage" "MdLibraryBooks" "MdLock" "MdLockOpen"
    "MdManageSearch" "MdMenu" "MdMenuBook" "MdNewLabel" "MdNightlightRound" "MdOpenInNew" "MdOutlineArrowOutward"
    "MdLibraryAddCheck" "MdOutlineAutoMode" "MdOutlineCancel" "MdOutlineCheck" "MdOutlineCloudDownload" "MdOutlineCloudUpload"
    "MdOutlineDarkMode" "MdOutlineDelete" "MdOutlineDragIndicator" "MdOutlineDownloadForOffline" "MdDownloadForOffline" "MdGraphicEq" "MdOfflinePin" "MdOutlineFileDownload" "MdOutlineSchedule" "MdOutlineEdit" "MdOutlineHeadphones"
    "MdOutlineInfo" "MdOutlineLightMode" "MdOutlineMenu" "MdOutlinePause" "MdOutlinePushPin" "MdOutlineScreenRotation"
    "MdOutlineSearch" "MdOutlineSensors" "MdOutlineTextRotationNone" "MdDeleteSweep" "MdPause" "MdPauseCircleFilled" "MdPlayArrow"
    "MdPlayCircleFilled" "MdPodcasts" "MdPushPin" "MdQrCode2" "MdRefresh" "MdRemove" "MdRestartAlt" "MdSearch"
    "MdComputer" "MdDevices" "MdSettings" "MdSmartphone" "MdWifiTethering" "RiWifiLine" "MdSkipNext" "MdSkipPrevious" "MdSort" "MdStop" "MdSync" "MdSyncProblem" "MdTaskAlt" "MdTextDecrease"
    "MdTextIncrease" "MdTextRotateVertical" "MdVolumeUp" "MdWarning" "MdZoomIn" "MdZoomOut" "MenuArrow" "PiBookmarkSimple" "PiBooks"
    "PiArrowsClockwise" "PiBookOpenText" "PiCards" "PiCardsThree" "PiCaretDown" "PiChartBar" "PiDotsThreeCircle" "PiDotsThreeVertical" "PiDotsThreeVerticalBold" "PiDownloadSimple" "PiExport" "PiFileCsv"
    "PiGear" "PiHighlighter" "PiHighlighterFill" "PiMagnifyingGlass" "PiMoon" "PiNotePencil" "PiPencilSimpleLine"
    "PiPlus" "PiRobot" "PiScribbleLoop" "PiSelectionAll" "PiSelectionAllFill" "PiSparkle" "PiSpeakerHigh" "PiSpinner"
    "PiSun" "PiTranslate" "PiUserCircle" "PiUserCircleCheck" "PiX" "RiArrowDownLine" "RiArrowGoBackLine"
    "RiArrowGoForwardLine" "RiArrowLeftDoubleLine" "RiArrowLeftSLine" "RiArrowRightDoubleLine" "RiArrowRightSLine"
    "RiBook3Line" "RiBookOpenLine" "RiBookReadLine" "RiBookmark3Line" "RiBookmarkFill" "RiBookmarkLine"
    "RiCheckboxCircleFill" "RiCloseLine" "RiDashboardLine" "RiDatabase2Line" "RiDeleteBin7Line" "RiDeleteBinLine"
    "RiDiscordLine" "RiDownloadCloud2Line" "RiEditLine" "RiEraserLine" "RiErrorWarningFill" "RiFolderOpenLine"
    "RiFontFamily" "RiFontSize" "RiListSettingsLine" "RiLoader2Line" "RiMarkPenLine" "RiBookMarkedLine" "RiBookShelfLine" "RiFileList3Line" "RiPlanetLine" "RiMarkdownLine" "RiPencilLine"
    "RiQuillPenLine" "RiRssLine" "RiSave3Line" "RiSendPlaneLine" "RiShareLine" "RiSparkling2Line" "RiTranslate2" "RiUploadCloud2Line"
    "RiVoiceAiFill" "RxLineHeight" "RxSlider" "SiDuckduckgo" "SiGoogle" "TbArrowAutofitHeight" "TbArrowAutofitWidth"
    "TbArrowBarToRight" "TbBoxMargin" "TbBrandBing" "TbCarouselHorizontal" "TbCarouselVertical" "TbColumns1"
    "MdAudiotrack" "RiBookletLine" "MdLink" "RiInformationLine" "RiDropboxLine" "RiGoogleLine" "RiMicrosoftLine" "RiCloudFill" "RiCloudLine" "RiCheckLine" "RiAlertLine" "RiSubtractLine" "RiHeadphoneLine" "LiaHeadphonesSolid" "TbRewindBackward15" "TbRewindForward30" "TbColumns2" "TbLayoutSidebar" "TbLayoutSidebarFilled" "TbMusicDown" "TbSunMoon" "TbTextDirectionRtl" "TreeItem" "Triangle" "VscLibrary"
    "VscSymbolColor" "WinClose" "WinMax" "WinMin" "WinRestore"
}

/// What stands for them in other looks: Google's own Material Symbols, and Ionicons, the nearest to Apple's that may be used
/// everywhere (SF Symbols are for apps on Apple's systems only). Where there is none it stays Readest's.
macro_rules! looks {
    ($($name:literal $google:literal $apple:tt,)*) => {
        const GOOGLE: &[(&str, &str, &[u8])] = &[$(($name, concat!("google/", $name), include_bytes!(concat!("../assets/icons/material/", $google, ".svg")))),*];
        const APPLE: &[(&str, &str, &[u8])] = &[$(($name, concat!("apple/", $name), looks!(@ $apple))),*];
    };
    (@ "") => { &[] };
    (@ $apple:literal) => { include_bytes!(concat!("../assets/icons/ionicons/", $apple, ".svg")) };
}

looks! {
    "AlertInfo" "info" "information-circle-outline", "BiPencil" "edit" "pencil-outline", "BsPencilSquare" "edit_square" "create-outline", "BsTranslate" "translate" "language-outline",
    "CgColorPicker" "colorize" "eyedrop-outline", "FaCheck" "check" "checkmark-outline", "FaChevronDown" "keyboard_arrow_down" "chevron-down-outline", "FaHeadphones" "headphones" "headset-outline",
    "FaSearch" "search" "search-outline", "FaTimes" "close" "close-outline", "FiBookOpen" "menu_book" "book-outline", "FiChevronDown" "keyboard_arrow_down" "chevron-down-outline",
    "FiChevronLeft" "chevron_left" "chevron-back-outline", "FiChevronUp" "keyboard_arrow_up" "chevron-up-outline", "FiCopy" "content_copy" "copy-outline", "FiImage" "image" "image-outline",
    "FiLink" "link" "link-outline", "FiMinus" "remove" "remove-outline", "FiPlus" "add" "add-outline", "FiSearch" "search" "search-outline", "FiShare" "ios_share" "share-outline",
    "HiOutlineFolder" "folder" "folder-outline", "HiOutlineFolderAdd" "create_new_folder" "", "HiOutlineFolderRemove" "folder_delete" "", "IoAccessibilityOutline" "accessibility_new" "accessibility-outline",
    "IoAdd" "add" "add-outline", "IoBook" "book-fill" "book", "IoBookmark" "bookmark-fill" "bookmark", "IoCaretBack" "arrow_left" "caret-back", "IoCaretForward" "arrow_right" "caret-forward",
    "IoCheckmarkCircle" "check_circle-fill" "checkmark-circle", "IoChevronBack" "chevron_left" "chevron-back-outline", "IoChevronDown" "keyboard_arrow_down" "chevron-down-outline",
    "IoChevronForward" "chevron_right" "chevron-forward-outline", "IoClose" "close" "close-outline", "IoCopyOutline" "content_copy" "copy-outline", "IoDownloadOutline" "download" "download-outline",
    "IoEllipsisVertical" "more_vert" "ellipsis-vertical", "IoExpand" "open_in_full" "expand-outline", "IoFileTray" "folder_open" "folder-open-outline", "IoFilter" "filter_list" "filter-outline",
    "IoGridOutline" "grid_view" "grid-outline", "IoHome" "home-fill" "home", "IoIosBuild" "build" "build-outline", "IoIosList" "format_list_bulleted" "list-outline", "IoLinkOutline" "link" "link-outline",
    "IoListOutline" "format_list_bulleted" "list-outline", "IoLocation" "location_on-fill" "location", "IoLockClosed" "lock-fill" "lock-closed", "IoMdArrowBack" "arrow_back" "arrow-back-outline",
    "IoMdCloseCircle" "cancel-fill" "close-circle", "IoMdCloseCircleOutline" "cancel" "close-circle-outline", "IoMdExpand" "fullscreen" "expand-outline", "IoPause" "pause-fill" "pause",
    "IoPhoneLandscapeOutline" "mobile_landscape" "phone-landscape-outline", "IoPhonePortraitOutline" "mobile" "phone-portrait-outline", "IoPlay" "play_arrow-fill" "play",
    "IoPlayCircle" "play_circle-fill" "play-circle", "IoPlaySkipBack" "skip_previous-fill" "play-skip-back", "IoPlaySkipForward" "skip_next-fill" "play-skip-forward", "IoPricetag" "sell-fill" "pricetag",
    "IoRemove" "remove" "remove-outline", "IoSettingsSharp" "settings-fill" "settings", "IoShareOutline" "ios_share" "share-outline", "IoShareSocialOutline" "share" "share-social-outline",
    "IoSync" "sync" "sync-outline", "IoText" "text_fields" "text-outline", "IoVolumeHigh" "volume_up-fill" "volume-high", "IoVolumeMediumOutline" "volume_up" "volume-medium-outline",
    "LiaCloudDownloadAltSolid" "cloud_download" "cloud-download-outline", "LiaCloudUploadAltSolid" "cloud_upload" "cloud-upload-outline", "LiaHandPointerSolid" "touch_app" "",
    "LiaHeadphonesSolid" "headphones" "headset-outline", "LiaInfoCircleSolid" "info" "information-circle-outline", "LuBookA" "dictionary" "book-outline", "LuBookPlus" "bookmark_add" "",
    "LuFolderPlus" "create_new_folder" "", "LuLibrary" "local_library" "library-outline", "LuRefreshCw" "refresh" "refresh-outline", "LuScanSearch" "frame_inspect" "scan-outline",
    "LuSparkles" "wand_stars" "sparkles-outline", "LuTrash2" "delete" "trash-outline", "MdAdd" "add" "add-outline", "MdAlarm" "alarm" "alarm-outline", "MdArrowBack" "arrow_back" "arrow-back-outline",
    "MdArrowBackIosNew" "arrow_back_ios_new" "chevron-back-outline", "MdArrowDropDown" "arrow_drop_down" "caret-down", "MdArrowDropDown" "arrow_drop_down" "chevron-down-outline",
    "MdArrowUpward" "arrow_upward" "arrow-up-outline", "MdBookmarkBorder" "bookmark" "bookmark-outline", "MdCalendarMonth" "calendar_month" "calendar-outline", "MdCallMerge" "call_merge" "git-merge-outline",
    "MdCheck" "check" "checkmark-outline", "MdCheckCircle" "check_circle-fill" "checkmark-circle", "MdCheckCircleOutline" "check_circle" "checkmark-circle-outline", "MdChecklist" "checklist" "checkbox-outline",
    "MdChevronLeft" "chevron_left" "chevron-back-outline", "MdChevronRight" "chevron_right" "chevron-forward-outline", "MdClose" "close" "close-outline",
    "MdCloudDownload" "cloud_download-fill" "cloud-download", "MdCloudSync" "cloud_sync" "cloud-outline", "MdCloudUpload" "cloud_upload-fill" "cloud-upload",
    "MdCollectionsBookmark" "collections_bookmark" "albums-outline", "MdComment" "comment" "chatbox-ellipses-outline", "MdComputer" "computer" "desktop-outline", "MdContentCopy" "content_copy" "copy-outline",
    "MdContentPaste" "content_paste" "clipboard-outline", "MdContrast" "contrast" "contrast-outline", "MdDataObject" "data_object" "code-slash-outline", "MdDelete" "delete" "trash-outline",
    "MdDeleteOutline" "delete" "trash-outline", "MdDeleteSweep" "delete_sweep" "trash-outline", "MdDevices" "devices" "", "MdDownloadForOffline" "download_for_offline-fill" "arrow-down-circle",
    "MdDragIndicator" "drag_indicator" "reorder-three-outline", "MdEdit" "edit" "pencil-outline", "MdError" "error-fill" "alert-circle", "MdExpandLess" "keyboard_arrow_up" "chevron-up-outline",
    "MdExpandMore" "keyboard_arrow_down" "chevron-down-outline", "MdFavorite" "favorite-fill" "heart", "MdFavoriteBorder" "favorite" "heart-outline", "MdFilterList" "filter_list" "filter-outline",
    "MdFolderOpen" "folder_open" "folder-open-outline", "MdFormatBold" "format_bold" "", "MdFormatListBulleted" "format_list_bulleted" "list-outline", "MdFormatUnderlined" "format_underlined" "",
    "MdGraphicEq" "graphic_eq" "pulse-outline", "MdHeadphones" "headphones" "headset-outline", "MdHistory" "history" "time-outline", "MdInfo" "info-fill" "information-circle",
    "MdInfoOutline" "info" "information-circle-outline", "MdKeyboardArrowLeft" "chevron_left" "chevron-back-outline", "MdKeyboardArrowRight" "chevron_right" "chevron-forward-outline",
    "MdKeyboardDoubleArrowLeft" "keyboard_double_arrow_left" "", "MdKeyboardDoubleArrowRight" "keyboard_double_arrow_right" "", "MdLabelOff" "label_off" "", "MdLabelOutline" "label" "pricetag-outline",
    "MdLanguage" "language" "globe-outline", "MdLibraryAddCheck" "library_add_check" "duplicate-outline", "MdLibraryBooks" "library_books" "library-outline", "MdLink" "link" "link-outline",
    "MdLock" "lock-fill" "lock-closed", "MdLockOpen" "lock_open" "lock-open-outline", "MdManageSearch" "manage_search" "", "MdMenu" "menu" "menu-outline", "MdMenuBook" "menu_book" "book-outline",
    "MdNewLabel" "new_label" "", "MdNightlightRound" "bedtime" "moon-outline", "MdOfflinePin" "offline_pin-fill" "checkmark-circle", "MdOpenInNew" "open_in_new" "open-outline",
    "MdOutlineArrowOutward" "arrow_outward" "", "MdOutlineAutoMode" "motion_mode" "", "MdOutlineCancel" "cancel" "close-circle-outline", "MdOutlineCheck" "check" "checkmark-outline",
    "MdOutlineCloudDownload" "cloud_download" "cloud-download-outline", "MdOutlineCloudUpload" "cloud_upload" "cloud-upload-outline", "MdOutlineDarkMode" "dark_mode" "moon-outline",
    "MdOutlineDelete" "delete" "trash-outline", "MdOutlineDownloadForOffline" "download_for_offline" "arrow-down-circle-outline", "MdOutlineDragIndicator" "drag_indicator" "reorder-three-outline",
    "MdOutlineEdit" "edit" "pencil-outline", "MdOutlineFileDownload" "download" "download-outline", "MdOutlineHeadphones" "headphones" "headset-outline", "MdOutlineInfo" "info" "information-circle-outline",
    "MdOutlineLightMode" "light_mode" "sunny-outline", "MdOutlineMenu" "menu" "menu-outline", "MdOutlinePause" "pause" "pause-outline", "MdOutlinePushPin" "keep" "pin-outline",
    "MdOutlineSchedule" "schedule" "time-outline", "MdOutlineScreenRotation" "mobile_rotate" "", "MdOutlineSearch" "search" "search-outline", "MdOutlineSensors" "sensors" "radio-outline",
    "MdOutlineTextRotationNone" "text_rotation_none" "", "MdPause" "pause-fill" "pause", "MdPauseCircleFilled" "pause_circle-fill" "pause-circle", "MdPlayArrow" "play_arrow-fill" "play",
    "MdPlayCircleFilled" "play_circle-fill" "play-circle", "MdPodcasts" "podcasts" "radio-outline", "MdPushPin" "keep-fill" "pin", "MdQrCode2" "qr_code_2" "qr-code-outline",
    "MdRefresh" "refresh" "refresh-outline", "MdRemove" "remove" "remove-outline", "MdRestartAlt" "restart_alt" "reload-outline", "MdRssFeed" "rss_feed" "logo-rss", "MdSearch" "search" "search-outline",
    "MdSettings" "settings" "settings-outline", "MdSkipNext" "skip_next-fill" "play-skip-forward", "MdSkipPrevious" "skip_previous-fill" "play-skip-back", "MdSmartphone" "mobile" "phone-portrait-outline",
    "MdSort" "sort" "swap-vertical-outline", "MdStop" "stop-fill" "stop", "MdSync" "sync" "sync-outline", "MdSyncProblem" "sync_problem" "", "MdTaskAlt" "task_alt" "checkmark-circle-outline",
    "MdTextDecrease" "text_decrease" "", "MdTextIncrease" "text_increase" "", "MdTextRotateVertical" "text_rotate_vertical" "", "MdVolumeUp" "volume_up" "volume-high-outline",
    "MdWarning" "warning-fill" "warning", "MdWifiTethering" "wifi_tethering" "radio-outline", "MdZoomIn" "zoom_in" "", "MdZoomOut" "zoom_out" "", "PiArrowsClockwise" "sync" "sync-outline",
    "PiBookOpenText" "dictionary" "book-outline", "PiBookmarkSimple" "bookmark" "bookmark-outline", "PiBooks" "library_books" "library-outline", "PiCards" "style" "albums-outline",
    "PiCardsThree" "style" "albums-outline", "PiCaretDown" "keyboard_arrow_down" "chevron-down-outline", "PiChartBar" "bar_chart" "stats-chart-outline",
    "PiDotsThreeCircle" "more_horiz" "ellipsis-horizontal-circle-outline", "PiDotsThreeVertical" "more_vert" "ellipsis-vertical", "PiDotsThreeVerticalBold" "more_vert" "ellipsis-vertical",
    "PiDownloadSimple" "download" "download-outline", "PiExport" "ios_share" "share-outline", "PiFileCsv" "csv" "document-text-outline", "PiGear" "settings" "settings-outline",
    "PiHighlighter" "ink_highlighter" "", "PiHighlighterFill" "ink_highlighter-fill" "", "PiMagnifyingGlass" "search" "search-outline", "PiMoon" "dark_mode" "moon-outline",
    "PiNotePencil" "note_alt" "create-outline", "PiPencilSimpleLine" "edit_square" "create-outline", "PiPlus" "add" "add-outline", "PiRobot" "smart_toy" "hardware-chip-outline",
    "PiScribbleLoop" "draw" "brush-outline", "PiSelectionAll" "select_all" "", "PiSelectionAllFill" "select_all" "", "PiSparkle" "wand_stars" "sparkles-outline",
    "PiSpeakerHigh" "volume_up" "volume-high-outline", "PiSun" "light_mode" "sunny-outline", "PiTranslate" "translate" "language-outline", "PiUserCircle" "account_circle" "person-circle-outline",
    "PiUserCircleCheck" "account_circle-fill" "person-circle", "PiX" "close" "close-outline", "RiAlertLine" "warning" "warning-outline", "RiArrowDownLine" "arrow_downward" "arrow-down-outline",
    "RiArrowGoBackLine" "undo" "arrow-undo-outline", "RiArrowGoForwardLine" "redo" "arrow-redo-outline", "RiArrowLeftDoubleLine" "keyboard_double_arrow_left" "",
    "RiArrowLeftSLine" "chevron_left" "chevron-back-outline", "RiArrowRightDoubleLine" "keyboard_double_arrow_right" "", "RiArrowRightSLine" "chevron_right" "chevron-forward-outline",
    "RiBook3Line" "book_2" "book-outline", "RiBookMarkedLine" "bookmark" "bookmark-outline", "RiBookOpenLine" "menu_book" "book-outline", "RiBookReadLine" "menu_book" "book-outline",
    "RiBookShelfLine" "newsstand" "library-outline", "RiBookletLine" "auto_stories" "", "RiBookmark3Line" "bookmark" "bookmark-outline", "RiBookmarkFill" "bookmark-fill" "bookmark",
    "RiBookmarkLine" "bookmark" "bookmark-outline", "RiCheckLine" "check" "checkmark-outline", "RiCheckboxCircleFill" "check_circle-fill" "checkmark-circle", "RiCloseLine" "close" "close-outline",
    "RiCloudFill" "cloud-fill" "cloud", "RiCloudLine" "cloud" "cloud-outline", "RiDashboardLine" "dashboard" "grid-outline", "RiDatabase2Line" "database" "server-outline",
    "RiDeleteBin7Line" "delete" "trash-outline", "RiDeleteBinLine" "delete" "trash-outline", "RiDownloadCloud2Line" "cloud_download" "cloud-download-outline", "RiEditLine" "edit_square" "create-outline",
    "RiEraserLine" "ink_eraser" "", "RiErrorWarningFill" "error-fill" "alert-circle", "RiFileList3Line" "article" "document-text-outline", "RiFolderOpenLine" "folder_open" "folder-open-outline",
    "RiFontFamily" "match_case" "", "RiFontSize" "format_size" "text-outline", "RiInformationLine" "info" "information-circle-outline", "RiListSettingsLine" "tune" "options-outline",
    "RiMarkPenLine" "ink_highlighter" "", "RiMarkdownLine" "markdown" "logo-markdown", "RiPencilLine" "edit" "pencil-outline", "RiPlanetLine" "public" "planet-outline",
    "RiQuillPenLine" "edit_note" "create-outline", "RiRssLine" "rss_feed" "logo-rss", "RiSave3Line" "save" "save-outline", "RiSendPlaneLine" "send" "send-outline", "RiShareLine" "share" "share-social-outline",
    "RiSparkling2Line" "wand_stars" "sparkles-outline", "RiSubtractLine" "remove" "remove-outline", "RiTranslate2" "translate" "language-outline", "RiUploadCloud2Line" "cloud_upload" "cloud-upload-outline",
    "RiVoiceAiFill" "voice_chat-fill" "", "RiWifiLine" "wifi" "wifi-outline", "RxLineHeight" "format_line_spacing" "", "RxSlider" "linear_scale" "options-outline", "TbArrowAutofitHeight" "fit_page_height" "",
    "TbArrowAutofitWidth" "fit_page_width" "", "TbArrowBarToRight" "keyboard_tab" "", "TbBoxMargin" "padding" "", "TbCarouselHorizontal" "view_carousel" "", "TbCarouselVertical" "view_day" "",
    "TbColumns1" "article" "", "TbColumns2" "two_pager" "", "TbLayoutSidebar" "left_panel_open" "", "TbLayoutSidebarFilled" "left_panel_close" "", "TbMusicDown" "music_note" "musical-notes-outline",
    "TbRewindForward30" "forward_30" "", "TbSunMoon" "routine" "contrast-outline", "TbTextDirectionRtl" "format_textdirection_r_to_l" "", "VscLibrary" "newsstand" "library-outline",
    "VscSymbolColor" "palette" "color-palette-outline",
}

/// The name of an icon in the look that all has now, and how many times as large it is drawn. Google's have room around
/// them, which only those of Readest's have that are Google's, too.
pub fn in_look(name: &'static str) -> (&'static str, f32) {
    let m = mods();
    let all = if m.material && m.look_icons { GOOGLE } else if m.liquid_glass && m.look_icons { APPLE } else { return (name, 1.) };
    all.binary_search_by_key(&name, |i| i.0).ok().map(|i| all[i]).filter(|i| !i.2.is_empty()).map_or((name, 1.), |i| (i.1, if m.material && !name.starts_with("Md") { 1.2 } else { 1. }))
}

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        let of = |all: &[(&str, &str, &'static [u8])], name: &str| all.iter().find(|i| i.0 == name).map(|i| i.2);
        Ok(match path.split_once('/') {
            Some(("google", name)) => of(GOOGLE, name),
            Some((_, name)) => of(APPLE, name),
            None => icon(path),
        }
        .map(Cow::Borrowed))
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

#[test]
fn icons_of_the_looks_are_found() {
    for all in [GOOGLE, APPLE] {
        assert!(all.is_sorted_by_key(|i| i.0));
        for (name, path, bytes) in all {
            assert!(icon(name).is_some(), "{name}");
            assert!(bytes.is_empty() || Assets.load(path).unwrap().is_some_and(|b| b.starts_with(b"<svg")), "{path}");
        }
    }
}
