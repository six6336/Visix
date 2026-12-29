//! The title's graphics settings the layer offers the player (the
//! settings file and the menu over the game, `larp_hle::settings`):
//! where each lies in the title's settings block, its type, the values
//! offered, and when a change reaches the picture.
//!
//! The block (0x6F8 bytes) is the one `frame_settings_mgr_apply` takes
//! and makes current: a profile part at +0x10 and the system part at
//! +0x450, whose graphics part is at +0x460, its advanced graphics part
//! at +0x4E0 and its video part at +0x628. Offsets here are of the
//! block, as read in the title's code.

/// The size of a settings block.
pub const BLOCK_SIZE: usize = 0x6F8;

/// How a field is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// One byte, 0 or 1.
    Bool,
    U32,
    I32,
    F32,
}

/// The title's screen effects the layer can leave out (`larp_gpu::postfx`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScreenEffect {
    DepthOfField,
    Vignette,
    HeatHaze,
    /// The dark screen edges, the vignette and the vignettes asked for, through the title's own
    /// post-processing values (`larp_hle::screenfx`): no program changes.
    Edges,
}

/// What an option sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    /// A field of the title's settings block, at this offset.
    Field { at: usize, kind: Kind },
    /// The render size while an upscaler of ours answers the title's, as
    /// a part of the output size (`apps/larp` `fsr_render_size`).
    UpscalerScale,
    /// The driver's low latency mode (`larp_gpu::reflex`): 0 off, 1 on,
    /// 2 on with boost.
    Reflex,
    /// NVIDIA Reflex 2 Frame Warp (`larp_gpu::skodar` `set_reflex2`): 0 off,
    /// 1 on. Needs `bin\reflex2\sl.latewarp.dll` (or `bin\streamline\`) and
    /// Skodar frame generation; only then does it do anything.
    Reflex2,
    /// What answers the title's upscaler (`larp_gpu::dlss`): 0 the
    /// title's own, 1 DLSS, 2 FSR.
    Upscaler,
    /// The upscaled picture's sharpening (`larp_gpu::sharpen`): 0 off
    /// to 1.
    Sharpening,
    /// The stabiliser of DLSS super resolution's picture
    /// (`larp_gpu::stabilise`): 0 off, 1 the notch, 2 the temporal part,
    /// 3 both, 4 both with looser thresholds.
    Stabilise,
    /// Live exposure brightness offset in EV (`larp_gpu::planes`): -2.0 to +2.0.
    Exposure,
    HudPlacement,
    HudScale,
    /// The pictures frame generation makes to each of the title's frames
    /// (`larp_gpu::dlssfg`): 0 none, 1 to 5.
    FrameGeneration,
    /// What generates them (`larp_gpu::dlssfg`): 1 DLSS, 2 FSR.
    FrameGenerator,
    /// The levels below the title's choice every streamed texture is asked
    /// for (`larp_gpu::cardmem` `ask_texture_drop`): 0 to 2.
    TextureDetail,
    /// Opt-in NVAPI CPU-Visible VRAM (CVV) for NVIDIA GPUs with Resizable BAR /
    /// expanded BAR1 (> 256 MiB) when D3D12 `GPU_UPLOAD` is unavailable: 0 off, 1 on.
    NvapiCvv,
    /// The title's first-person view (`larp_hle::firstperson`): 0 off,
    /// 1 on.
    FirstPerson,
    /// The first-person view's horizontal field of view in degrees at 16:9
    /// (`apps/larp` `first_person_fov`); default leaves the camera alone.
    FirstPersonFov,
    /// Rain that falls from the title's rain clouds (`apps/larp` `rain`): 0 off, 1 on.
    RainFix,
    /// The title's stuck season and weather locks (`apps/larp` `weather`): 0 off, 1 on.
    WeatherFix,
    /// One of the title's screen effects (`larp_gpu::postfx`): 0 left out, 1 kept.
    ScreenEffect(ScreenEffect),
    /// The anisotropic level of the title's surface texture samplers (`larp_gpu::aniso`): 0 the
    /// title's own, else 2 to 16.
    TextureFiltering,
    /// Ray-traced reflections traced on the full grid at every quality level (`apps/larp`
    /// `full_reflections`): 0 the title's own, 1 full.
    FullReflections,
    /// Hair in the sun's own tiled hair shadows (`apps/larp` `hair`): 0 the title's own, 1 on.
    HairTileShadows,
    /// The indirect light's resolve with a longer memory (`larp_gpu::shader_replace::ask_steady`): 0 the title's own, 1 on.
    SteadyLight,
    /// Larger shadow maps for lamps (`apps/larp` `lamp_shadows`): 0 the title's own, 1 on.
    LampShadows,
    /// Whether the swap chain presents from a queue of its own (`larp_gpu::host::present_queue_wanted`).
    PresentQueue,
    /// DLSS Ray Reconstruction in place of DLSS (`larp-gpu` `rr`).
    RayReconstruction,
    /// The title's reflection denoiser (`larp-hle` `rt_clarity`): 0 off, 1 crisp, 2 raw, 3 auto.
    ReflectionClarity,
    /// Display language for the layer's menu, overlay and advisor
    /// (`larp_core::i18n`): index into `LANGUAGE_TAGS`, or `None` for auto.
    Language,
    /// A size, two u32 fields of the title's settings block: the width at
    /// `width_at`, the height at `height_at`. Its choices' values are
    /// [`size`]'s.
    OutputSize { width_at: usize, height_at: usize },
}

impl Target {
    /// The text of what the layer does with one of its own options left
    /// at default; `None` for a field of the title's, whose default is the
    /// title's value.
    pub const fn layer_default(self) -> Option<&'static str> {
        match self {
            Target::Field { .. } | Target::OutputSize { .. } => None,
            Target::Upscaler => Some("DLSS where the card has it, else FSR"),
            Target::UpscalerScale => Some("performance"),
            Target::Sharpening => Some("0.2"),
            Target::Stabilise => Some("on"),
            Target::Exposure => Some("0.0 EV"),
            Target::HudPlacement => Some("centered"),
            Target::HudScale => Some("100%"),
            Target::Reflex => Some("on"),
            Target::Reflex2 => Some("off"),
            Target::FrameGeneration => Some("off"),
            Target::FrameGenerator => Some("DLSS where the card has it, else FSR"),
            Target::TextureDetail => Some("full"),
            Target::NvapiCvv => Some("off"),
            Target::Language => Some("auto"),
            Target::FirstPerson => Some("off"),
            Target::FirstPersonFov => Some("game"),
            Target::RainFix => Some("on"),
            Target::WeatherFix => Some("on"),
            Target::ScreenEffect(ScreenEffect::HeatHaze) => Some("off"),
            Target::ScreenEffect(_) => Some("on"),
            Target::TextureFiltering => Some("off"),
            Target::FullReflections => Some("off"),
            Target::HairTileShadows => Some("off"),
            Target::SteadyLight => Some("on"),
            Target::LampShadows => Some("off"),
            Target::PresentQueue => Some("auto"),
            Target::RayReconstruction => Some("off"),
            Target::ReflectionClarity => Some("off"),
        }
    }

    /// Whether it sets fields of the title's settings block (else it is one
    /// of the layer's own options).
    pub const fn in_block(self) -> bool {
        match self {
            Target::Field { .. } | Target::OutputSize { .. } => true,
            Target::UpscalerScale
            | Target::Reflex
            | Target::Reflex2
            | Target::Upscaler
            | Target::Sharpening
            | Target::Stabilise
            | Target::HudPlacement
            | Target::HudScale
            | Target::Exposure
            | Target::FrameGeneration
            | Target::FrameGenerator
            | Target::TextureDetail
            | Target::NvapiCvv
            | Target::FirstPerson
            | Target::FirstPersonFov
            | Target::RainFix
            | Target::WeatherFix
            | Target::ScreenEffect(_)
            | Target::TextureFiltering
            | Target::FullReflections
            | Target::HairTileShadows
            | Target::SteadyLight
            | Target::LampShadows
            | Target::PresentQueue
            | Target::RayReconstruction
            | Target::ReflectionClarity
            | Target::Language => false,
        }
    }
}

/// A size as one number, a [`Choice`]'s value for [`Target::OutputSize`]:
/// width x 65536 + height. Both sides are below 65536, so the number is
/// below 2^32 and an f64 holds it exactly; [`size_of`] gives the two back.
pub const fn size(width: u32, height: u32) -> f64 {
    (width as u64 * 65536 + height as u64) as f64
}

/// The width and the height of a number made by [`size`].
pub fn size_of(v: f64) -> (u32, u32) {
    let n = v as u64;
    ((n >> 16) as u32, (n & 0xFFFF) as u32)
}

/// When a changed value reaches the game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum When {
    /// While it runs: the title does not list the field among those
    /// whose change needs a restart (`frame_settings_needs_restart_cmp`),
    /// and the change goes the way the title's own changes go (its
    /// settings manager's set, then its commit at the manager's update).
    Now,
    /// While it runs, by the title's frame reset: the title lists the
    /// field among those whose change it keeps apart
    /// (`frame_settings_needs_restart_cmp`). Its settings manager's set
    /// puts such a change into its restart-pending block and asks for a
    /// frame reset; at the next frame boundary the render thread commits
    /// the block, gives the alias pool back, runs the 48 callbacks that
    /// make the targets, pools and passes again from the current
    /// settings, and builds the pool anew (the frame reset).
    /// The change goes to the same set as one that takes
    /// effect at once.
    Reset,
    /// At the next start, for the reason given: the field's only reader
    /// runs once.
    Start(&'static str),
}

/// The page of the menu and the section of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// Fields whose effect was read in the title's code, and the layer's
    /// own option.
    Picture,
    /// Fields the title reads whose effect on this host is not known.
    Untested,
}

/// One value offered: its text in the file and the menu, and the number
/// stored (as the field's kind; for one of the layer's own options, as its
/// [`Target`] says).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Choice {
    pub text: &'static str,
    pub value: f64,
}

/// One option of the file and the menu.
#[derive(Debug, Clone, Copy)]
pub struct Setting {
    /// The file's key (ours, not the title's).
    pub key: &'static str,
    pub page: Page,
    pub label: &'static str,
    /// What it does, in one line.
    pub about: &'static str,
    pub target: Target,
    pub choices: &'static [Choice],
    pub when: When,
    /// An environment variable that sets the same thing and wins over
    /// the file.
    pub env: Option<&'static str>,
}

const fn c(text: &'static str, value: f64) -> Choice {
    Choice { text, value }
}

const SWITCH: &[Choice] = &[c("off", 0.0), c("on", 1.0)];
/// The title's quality levels (its enum table 0x146D70D18 also has
/// Custom 4 and Special 5, which are not offered).
const QUALITY: &[Choice] = &[c("low", 0.0), c("medium", 1.0), c("high", 2.0), c("ultra", 3.0)];

const fn field(at: usize, kind: Kind) -> Target {
    Target::Field { at, kind }
}

const fn untested(
    key: &'static str,
    label: &'static str,
    about: &'static str,
    at: usize,
    kind: Kind,
    choices: &'static [Choice],
    when: When,
) -> Setting {
    Setting { key, page: Page::Untested, label, about, target: field(at, kind), choices, when, env: None }
}

/// Every option, in the order of the file and the menu. Left out of the
/// title's graphics, advanced graphics and video parts: what the layer's
/// presentation decides on this host (adapter and output, the other
/// resolutions, refresh rate, the window, triple buffering) and the HDR
/// fields (the layer's swap chain is not an HDR one).
pub const SETTINGS: &[Setting] = &[
    Setting {
        key: "language",
        page: Page::Picture,
        label: "Language",
        about: "Display language for the menu, performance overlay and advisor. Takes effect immediately.",
        target: Target::Language,
        choices: &[
            c("en", 0.0),
            c("de", 1.0),
            c("fr", 2.0),
            c("pl", 3.0),
            c("tr", 4.0),
            c("zh-CN", 5.0),
            c("zh-TW", 6.0),
            c("es", 7.0),
            c("pt-BR", 8.0),
            c("ru", 9.0),
        ],
        when: When::Now,
        env: Some("LARP_LANGUAGE"),
    },
    Setting {
        key: "resolution",
        page: Page::Picture,
        label: "Resolution",
        about: "Output size the title renders at: its window, its back buffers and the targets sized from the output (the render size is a part of it).",
        // video.resolutionFullscreen: frame_settings_fill_device_cfg copies
        // it into the device config and takes the mode of that size from
        // the title's own fixed list (these five sizes; one not in it
        // becomes a listed one there, while the frame resets take the
        // setting as it is). rdev_init makes the window and the back
        // buffers at the config's size, once; nothing makes the back
        // buffers again for a changed size.
        target: Target::OutputSize { width_at: 0x654, height_at: 0x658 },
        choices: &[
            c("5160x2160", size(5160, 2160)),
            c("5120x2160", size(5120, 2160)),
            c("3840x2160", size(3840, 2160)),
            c("5120x1440", size(5120, 1440)),
            c("3440x1440", size(3440, 1440)),
            c("2560x1600", size(2560, 1600)),
            c("2560x1440", size(2560, 1440)),
            c("1920x1200", size(1920, 1200)),
            c("1920x1080", size(1920, 1080)),
            c("1664x936", size(1664, 936)),
            c("1280x720", size(1280, 720)),
        ],
        when: When::Start("the title makes its window and back buffers at this size once, at start"),
        env: Some("LARP_RESOLUTION"),
    },
    Setting {
        key: "frame_rate",
        page: Page::Picture,
        label: "Frame-rate cap",
        about: "Frames a second the title aims for: the frame interval it asks for and the least step of its game clock.",
        // video.frameRateLimit: frame_settings_apply_display_q makes the
        // target interval and the game timer's least step from it at
        // every apply.
        target: field(0x660, Kind::U32),
        choices: &[
            c("25", 25.0),
            c("30", 30.0),
            c("40", 40.0),
            c("60", 60.0),
            c("120", 120.0),
            c("240", 240.0),
            c("unlimited", 1000.0),
        ],
        when: When::Now,
        env: Some("LARP_FRAME_RATE"),
    },
    Setting {
        key: "upscaler",
        page: Page::Picture,
        label: "Upscaler",
        about: "What upscales the picture: NVIDIA DLSS, AMD FSR (FSR 4 on the AMD cards that have it, else FSR 3.1), DittoSR (its folder dittosr beside larp.exe, or LARP_DITTOSR_PATH), or Intel XeSS (xess\\libxess.dll beside larp.exe, or LARP_XESS_PATH), in place of the title's own, which renders at two thirds of the output size.",
        target: Target::Upscaler,
        choices: &[c("off", 0.0), c("dlss", 1.0), c("fsr", 2.0), c("dittosr", 3.0), c("xess", 4.0)],
        when: When::Reset,
        env: Some("LARP_UPSCALER"),
    },
    Setting {
        key: "upscaler_mode",
        page: Page::Picture,
        label: "Upscaler mode",
        about: "Render size while DLSS, FSR or DittoSR upscales, each side as a part of the output's: native 1 (anti-aliasing alone), ultra quality 0.77, quality 0.667, balanced 0.58, performance 0.5, ultra performance 0.333, to the nearest multiple of 16 pixels.",
        target: Target::UpscalerScale,
        choices: &[
            c("native", 1.0),
            c("ultra quality", 0.77),
            c("quality", 2.0 / 3.0),
            c("balanced", 0.58),
            c("performance", 0.5),
            c("ultra performance", 1.0 / 3.0),
        ],
        when: When::Reset,
        env: Some("LARP_UPSCALER_SCALE"),
    },
    Setting {
        key: "upscaler_stabilise",
        page: Page::Picture,
        label: "DLSS stabiliser",
        about: "Takes the fine shimmer that half-size ray-traced reflections and shadows leave out of DLSS's picture: notch takes out patterns that alternate every pixel (native render size only), temporal steadies pixels that flicker with the last frames, on does both, strong does both with looser thresholds and on moving pixels too. Not for Ray Reconstruction, FSR or DittoSR.",
        target: Target::Stabilise,
        choices: &[c("off", 0.0), c("notch", 1.0), c("temporal", 2.0), c("on", 3.0), c("strong", 4.0)],
        when: When::Now,
        env: Some("LARP_DLSS_STABILISE"),
    },
    Setting {
        key: "upscaler_sharpening",
        page: Page::Picture,
        label: "Upscaler sharpening",
        about: "Sharpening of the upscaled picture: FSR's own under FSR, NVIDIA Image Scaling's under DLSS, none with the title's own upscaler. DittoSR sharpens by its own dittosr.ini (sharpness). The title's own sharpening never runs with an upscaler.",
        target: Target::Sharpening,
        choices: &[
            c("off", 0.0),
            c("0.1", 0.1),
            c("0.2", 0.2),
            c("0.3", 0.3),
            c("0.4", 0.4),
            c("0.5", 0.5),
            c("0.6", 0.6),
            c("0.7", 0.7),
            c("0.8", 0.8),
            c("0.9", 0.9),
            c("1", 1.0),
        ],
        when: When::Now,
        env: Some("LARP_SHARPENING"),
    },
    Setting {
        key: "hud_placement",
        page: Page::Picture,
        label: "HUD placement",
        about: "Experimental radar placement on native ultrawide output.",
        target: Target::HudPlacement,
        choices: &[c("centered", 0.0), c("screen edges", 1.0)],
        when: When::Now,
        env: Some("LARP_HUD_PLACEMENT"),
    },
    Setting {
        key: "hud_scale",
        page: Page::Picture,
        label: "HUD scale",
        about: "Experimental radar size, anchored at the bottom left.",
        target: Target::HudScale,
        choices: &[c("50%", 0.5), c("75%", 0.75), c("100%", 1.0), c("125%", 1.25), c("150%", 1.5)],
        when: When::Now,
        env: Some("LARP_HUD_SCALE"),
    },
    Setting {
        key: "exposure",
        page: Page::Picture,
        label: "Exposure (EV)",
        about: "Live brightness offset in EV for the finished picture (-2.0 to +2.0 EV). Works immediately without restarting.",
        target: Target::Exposure,
        choices: &[
            c("-2.0", -2.0),
            c("-1.5", -1.5),
            c("-1.0", -1.0),
            c("-0.75", -0.75),
            c("-0.5", -0.5),
            c("-0.25", -0.25),
            c("0.0", 0.0),
            c("+0.25", 0.25),
            c("+0.5", 0.5),
            c("+0.75", 0.75),
            c("+1.0", 1.0),
            c("+1.5", 1.5),
            c("+2.0", 2.0),
        ],
        when: When::Now,
        env: Some("LARP_EXPOSURE"),
    },
    Setting {
        key: "frame_generation",
        page: Page::Picture,
        label: "Frame generation",
        about: "Pictures generated between the title's frames: one to five to each (2x to 6x; FSR and DittoSR make one). Needs DLSS, FSR or DittoSR upscaling.",
        target: Target::FrameGeneration,
        choices: &[c("off", 0.0), c("2x", 1.0), c("3x", 2.0), c("4x", 3.0), c("5x", 4.0), c("6x", 5.0)],
        when: When::Now,
        env: Some("LARP_FRAME_GENERATION"),
    },
    Setting {
        key: "frame_generator",
        page: Page::Picture,
        label: "Frame generator",
        about: "What generates the pictures between the title's frames: NVIDIA DLSS frame generation, AMD FSR's, MVFG, the layer's own (any card, up to 6x), or DittoSR's (its ini's frame_gen=1), or Skodar (NVIDIA DLSS frame generation through Streamline, whose swap chain shows and paces the frames; RTX 40 and 50, Streamline's files in the streamline folder beside larp.exe; a change to or from it takes effect at the next start). Each works with each upscaler.",
        target: Target::FrameGenerator,
        choices: &[c("dlss", 1.0), c("fsr", 2.0), c("mvfg", 3.0), c("ditto", 4.0), c("skodar", 5.0)],
        when: When::Now,
        env: Some("LARP_FRAME_GENERATOR"),
    },
    Setting {
        key: "reflex",
        page: Page::Picture,
        label: "NVIDIA Reflex",
        about: "The driver starts each frame's game tick as late as the card can take the frame, so what the pad does shows sooner. Boost also holds the card at its highest clock. NVIDIA cards.",
        target: Target::Reflex,
        choices: &[c("off", 0.0), c("on", 1.0), c("boost", 2.0)],
        when: When::Now,
        env: Some("LARP_REFLEX"),
    },
    Setting {
        key: "reflex2",
        page: Page::Picture,
        label: "Reflex 2 Frame Warp",
        about: "NVIDIA Reflex 2 Frame Warp: just before the screen, the finished picture is turned to your newest mouse movement, so the camera answers the mouse sooner. Mouse only; NVIDIA Reflex must be on; off while frame generation is on. Uses NVIDIA's nvngx_latewarp.dll (310.7 or newer) in the dlss folder; without it, Visix's own warp. Takes effect at the next start.",
        target: Target::Reflex2,
        choices: &[c("off", 0.0), c("on", 1.0)],
        when: When::Start("Frame Warp is set up once, when the game starts"),
        env: Some("LARP_REFLEX2"),
    },
    Setting {
        key: "texture_detail",
        page: Page::Picture,
        label: "Texture detail",
        about: "Streamed textures one or two levels coarser than the title asks for, at every distance: each level down takes about three quarters off the nearest textures' memory on the card. For a card whose memory fills (the VRAM row of the panel, F9).",
        target: Target::TextureDetail,
        choices: &[c("full", 0.0), c("1 level down", 1.0), c("2 levels down", 2.0)],
        when: When::Now,
        env: Some("LARP_TEXTURE_DETAIL"),
    },
    Setting {
        key: "nvapi_cvv",
        page: Page::Picture,
        label: "NVAPI CPU-Visible VRAM (CVV)",
        about: "Opt-in NVIDIA NVAPI CPU-visible VRAM for NVIDIA GPUs with Resizable BAR / expanded BAR1 (> 256 MiB) when D3D12 GPU_UPLOAD is unavailable (e.g. RTX 20 Turing or Windows 10 / pre-24H2 RTX 30/40/50). Off by default; takes effect on next start.",
        target: Target::NvapiCvv,
        choices: &[c("off", 0.0), c("on", 1.0)],
        when: When::Start("host GPU upload buffers are chosen once at device startup"),
        env: Some("LARP_CVV"),
    },
    Setting {
        key: "first_person",
        page: Page::Picture,
        label: "First-person view",
        about: "The view from the character's eyes, on foot and driving (the title has it, no control of its reaches it). F7 switches it too. Game build 1.0.2.1 only.",
        target: Target::FirstPerson,
        choices: SWITCH,
        when: When::Now,
        env: Some("LARP_FIRST_PERSON"),
    },
    Setting {
        key: "rain_fix",
        page: Page::Picture,
        label: "Rain fix",
        about: "Rain that falls: most of the game's rain weathers bring the clouds and no drops, and this gives them the game's own rain of their kind. Story missions keep the game's weather. Rain takes some of the card's time while it falls. Game build 1.0.2.1 only.",
        target: Target::RainFix,
        choices: SWITCH,
        when: When::Now,
        env: Some("LARP_RAIN_FIX"),
    },
    Setting {
        key: "weather_fix",
        page: Page::Picture,
        label: "Weather fix",
        about: "Lets go of weather a mission left locked and moves the season on with the story (it can stay on the first chapter's winter). The season is kept in your saves, also with this off again. Game build 1.0.2.1 only.",
        target: Target::WeatherFix,
        choices: SWITCH,
        when: When::Start("the weather hooks are placed once, before the game starts"),
        env: Some("LARP_WEATHER_FIX"),
    },
    Setting {
        key: "depth_of_field",
        page: Page::Picture,
        label: "Depth of field",
        about: "Off: no depth-of-field blur, so the far background and everything near stay sharp. Cutscenes lose their blurred backgrounds too. Takes effect at the next start.",
        target: Target::ScreenEffect(ScreenEffect::DepthOfField),
        choices: SWITCH,
        when: When::Start("the title's programs are translated with it once, at start"),
        env: Some("LARP_DEPTH_OF_FIELD"),
    },
    Setting {
        key: "vignette",
        page: Page::Picture,
        label: "Vignette",
        about: "Off: the corners of the picture are not darkened. Takes effect at the next start.",
        target: Target::ScreenEffect(ScreenEffect::Vignette),
        choices: SWITCH,
        when: When::Start("the title's programs are translated with it once, at start"),
        env: Some("LARP_VIGNETTE"),
    },
    Setting {
        key: "heat_haze",
        page: Page::Picture,
        label: "Heat haze",
        about: "Off: no shimmer over hot ground; the sky and the air stay as they are. Takes effect at the next start.",
        target: Target::ScreenEffect(ScreenEffect::HeatHaze),
        choices: SWITCH,
        when: When::Start("the title's programs are translated with it once, at start"),
        env: Some("LARP_HEAT_HAZE"),
    },
    Setting {
        key: "screen_edges",
        page: Page::Picture,
        label: "Dark screen edges",
        about: "Off: the top, bottom and sides of the picture are not darkened, nor its edges while aiming or at speed. Still: only the darkening while aiming and at speed is left out. The game's own values are changed, not its shaders, so the sky shows no blocks. Takes effect at once.",
        target: Target::ScreenEffect(ScreenEffect::Edges),
        choices: &[c("off", 0.0), c("still", 2.0), c("on", 1.0)],
        when: When::Now,
        env: Some("LARP_SCREEN_EDGES"),
    },
    Setting {
        key: "texture_filtering",
        page: Page::Picture,
        label: "Texture filtering",
        about: "Anisotropic filtering of the game's surface textures: roads, walls and ground stay sharp at a slant. 16x is the sharpest; off keeps the game's own. Costs a little of the card's time. Takes effect at the next start.",
        target: Target::TextureFiltering,
        choices: &[c("off", 0.0), c("2x", 2.0), c("4x", 4.0), c("8x", 8.0), c("16x", 16.0)],
        when: When::Start("textures take their filtering as the game loads them"),
        env: Some("LARP_TEXTURE_FILTERING"),
    },
    Setting {
        key: "full_reflections",
        page: Page::Picture,
        label: "Full-detail reflections",
        about: "Ray-traced reflections are traced for every pixel at every quality level, as the title does only at its highest. Sharper reflections in glass, water and paint; costs the card a good deal. Takes effect at the next start.",
        target: Target::FullReflections,
        choices: SWITCH,
        when: When::Start("the title's quality table is changed before it starts"),
        env: Some("LARP_FULL_REFLECTIONS"),
    },
    Setting {
        key: "hair_tile_shadows",
        page: Page::Picture,
        label: "Hair sun shadows",
        about: "Hair is shaded by the sun with the game's own hair shadows, which it leaves out at its low local shadow quality: hair lit from behind or beside no longer glows through. Takes effect at the next start.",
        target: Target::HairTileShadows,
        choices: SWITCH,
        when: When::Start("one place of the title's code is changed before it starts"),
        env: Some("LARP_HAIR_TILE_SHADOWS"),
    },
    Setting {
        key: "lamp_shadows",
        page: Page::Picture,
        label: "Finer lamp shadows",
        about: "Lamps and headlights get larger shadow maps, so the edges of their shadows show fewer blocks. Uses a lot of card memory. Off: the game's own. Takes effect at the next start.",
        target: Target::LampShadows,
        choices: SWITCH,
        when: When::Start("a few places of the title's code are changed before it starts"),
        env: Some("LARP_LAMP_SHADOWS"),
    },
    Setting {
        key: "steady_light",
        page: Page::Picture,
        label: "Steady indirect light",
        about: "Light reflected from walls, floors and leaves keeps a longer memory, so it does not flicker indoors or while the camera turns. If light or shadow trails behind moving things, turn it off. Takes effect at the next start; one shader is compiled again.",
        target: Target::SteadyLight,
        choices: SWITCH,
        when: When::Start("the program is chosen once, at start"),
        env: Some("LARP_STEADY_LIGHT"),
    },
    Setting {
        key: "present_queue",
        page: Page::Picture,
        label: "Separate present queue",
        about: "Shows the picture from a queue of its own, so frame generation does not hold the card's main queue at each present: the next frame starts sooner. auto: only with DLSS frame generation (Skodar) on at the start; nothing else gains from it, and on some cards it ends the game with 0x887A002B. Takes effect at the next start.",
        target: Target::PresentQueue,
        choices: &[c("off", 0.0), c("on", 1.0), c("auto", 2.0)],
        when: When::Start("the swap chain is made with its queue as the game starts"),
        env: Some("LARP_PRESENT_QUEUE"),
    },
    Setting {
        key: "ray_reconstruction",
        page: Page::Picture,
        label: "Ray Reconstruction",
        about: "DLSS Ray Reconstruction in place of plain DLSS: the same network upscales and cleans the ray-traced reflections and shadows. Needs nvngx_dlssd.dll and the DLSS upscaler; takes more of the card's time and memory. A frame it cannot do goes to plain DLSS.",
        target: Target::RayReconstruction,
        choices: &[c("off", 0.0), c("on", 1.0)],
        when: When::Now,
        env: Some("LARP_RR"),
    },
    Setting {
        key: "reflection_clarity",
        page: Page::Picture,
        label: "Reflection clarity",
        about: "The game's own reflection cleaning. crisp: a shorter history and lighter blur, so reflections stay sharper in motion (for plain DLSS). raw: the game's reflection cleaning off and the noisy reflections straight to Ray Reconstruction, which cleans them (crisp without it). auto: raw with Ray Reconstruction, else crisp. Shadows, lighting and trace distance stay the game's. Game build 1.0.2.1 only.",
        target: Target::ReflectionClarity,
        choices: &[c("off", 0.0), c("crisp", 1.0), c("raw", 2.0), c("auto", 3.0)],
        when: When::Now,
        env: Some("LARP_RT_CLARITY"),
    },
    Setting {
        key: "first_person_fov",
        page: Page::Picture,
        label: "First-person field of view",
        about: "The first-person view's horizontal field of view in degrees at 16:9; a zoom keeps its ratio. Default: the game's own. Game build 1.0.2.1 only.",
        target: Target::FirstPersonFov,
        choices: &[
            c("70", 70.0), c("75", 75.0), c("80", 80.0), c("85", 85.0), c("90", 90.0), c("95", 95.0),
            c("100", 100.0), c("105", 105.0), c("110", 110.0), c("115", 115.0), c("120", 120.0),
        ],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "scaling_mode",
        page: Page::Picture,
        label: "Render scale (title's)",
        about: "Hardly of use on PC: with the game's own upscaler the game renders at 2/3 of the output, also at 1/1. For the full size: DLSS or FSR, mode native.",
        // advancedGraphics.scalingMode: frame_render_ratio_by_mode_q.
        target: field(0x594, Kind::I32),
        choices: &[
            c("1/1", 0.0),
            c("1/2", 1.0),
            c("2/3", 2.0),
            c("3/4", 3.0),
            c("4/5", 4.0),
            c("5/6", 5.0),
            c("7/8", 6.0),
            c("9/10", 7.0),
            c("11/12", 8.0),
            c("14/15", 9.0),
            c("29/30", 10.0),
        ],
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "taa",
        page: Page::Picture,
        label: "Temporal anti-aliasing",
        about: "The title's temporal anti-aliasing: 0 turns it off, above 0 on. Under DLSS, FSR and DittoSR the title already runs its FidelityFX path instead of its own TAA2 pass, so leave it at default (the title's own value).",
        // graphics.taa: frame_settings_apply_sharpen_taa_fsr (> 0, == 1).
        target: field(0x4CC, Kind::I32),
        choices: &[c("0", 0.0), c("1", 1.0), c("2", 2.0)],
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "motion_blur",
        page: Page::Picture,
        label: "Motion blur",
        about: "The title's motion blur.",
        // advancedGraphics.motionBlur: frame_settings_apply_motion_blur.
        target: field(0x56C, Kind::Bool),
        choices: SWITCH,
        when: When::Reset,
        env: None,
    },
    Setting {
        key: "motion_blur_limit",
        page: Page::Picture,
        label: "Motion blur limit",
        about: "Longest blur, the limit of the motion blur's length (the title's default is 16).",
        // advancedGraphics.motionBlurLimit: read every frame by
        // frame_settings_apply_motion_blur.
        target: field(0x570, Kind::F32),
        choices: &[c("4", 4.0), c("8", 8.0), c("12", 12.0), c("16", 16.0), c("24", 24.0), c("32", 32.0)],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "motion_blur_scale",
        page: Page::Picture,
        label: "Motion blur scale",
        about: "Strength of the motion blur, a factor on its length (the title's default is 1).",
        target: field(0x574, Kind::F32),
        choices: &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0)],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "gamma",
        page: Page::Picture,
        label: "Gamma",
        about: "The picture's gamma, 2.4 at the title's default of 15 (gamma x 0.0533 + 1.6).",
        // graphics.gamma: frame_render_settings_init_q at the renderer's
        // start, and frame_settings_listener_gamma_q, a listener of the
        // settings manager's, at every apply that changes it.
        target: field(0x490, Kind::U32),
        choices: &[
            c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0), c("5", 5.0), c("6", 6.0), c("7", 7.0),
            c("8", 8.0), c("9", 9.0), c("10", 10.0), c("11", 11.0), c("12", 12.0), c("13", 13.0), c("14", 14.0),
            c("15", 15.0), c("16", 16.0), c("17", 17.0), c("18", 18.0), c("19", 19.0), c("20", 20.0), c("21", 21.0),
            c("22", 22.0), c("23", 23.0), c("24", 24.0), c("25", 25.0), c("26", 26.0), c("27", 27.0), c("28", 28.0),
            c("29", 29.0), c("30", 30.0),
        ],
        when: When::Now,
        env: None,
    },
    Setting {
        key: "sync_interval",
        page: Page::Picture,
        label: "Sync interval",
        about: "Display refreshes a frame; it sets the frame rate only while the frame-rate cap is 0.",
        // video.vSync: frame_settings_target_fps.
        target: field(0x664, Kind::U32),
        choices: &[c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0)],
        when: When::Reset,
        env: None,
    },
    untested("desired_fps", "Desired frame rate", "A frame rate the title keeps beside the cap; no reader of it was found.", 0x49c, Kind::U32, &[c("30", 30.0), c("40", 40.0), c("60", 60.0)], When::Now),
    untested("ambient_lighting_quality", "Ambient lighting quality", "Quality of the ambient lighting.", 0x494, Kind::I32, QUALITY, When::Reset),
    untested("directional_shadow_quality", "Sun shadow quality", "Quality of the sun's shadows.", 0x4a0, Kind::I32, QUALITY, When::Reset),
    // Not When::Reset: the title keeps the least GI probe spacing it has had for the whole session
    // (min of the two), so after Ultra a lower tier is not clean before a new start (Legend 8562474).
    untested("global_illumination_quality", "Global illumination quality", "Quality of the global illumination.", 0x4a8, Kind::I32, QUALITY, When::Start("the title keeps its smallest GI probe spacing for the whole session")),
    untested("graphics_quality_preset", "Graphics quality preset", "The title's graphics preset number; no reader of it was found.", 0x4ac, Kind::F32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)], When::Now),
    untested("lighting_quality", "Lighting quality", "Quality of the lighting.", 0x4b4, Kind::I32, QUALITY, When::Now),
    untested("local_shadow_quality", "Local shadow quality", "Quality of the shadows of local lights.", 0x4b8, Kind::I32, QUALITY, When::Reset),
    untested("mirror_quality", "Mirror quality", "Quality of mirror reflections.", 0x4bc, Kind::I32, QUALITY, When::Reset),
    untested("particle_quality", "Particle quality", "Quality of particles.", 0x4c0, Kind::I32, QUALITY, When::Now),
    untested("reflection_quality", "Reflection quality", "Quality of reflections.", 0x4c4, Kind::I32, QUALITY, When::Reset),
    untested("subsurface_scatter_quality", "Subsurface scattering", "Quality of subsurface scattering (skin and the like).", 0x4c8, Kind::I32, QUALITY, When::Reset),
    untested("tessellation", "Tessellation", "Tessellation level.", 0x4d0, Kind::I32, QUALITY, When::Now),
    untested("texture_quality", "Texture quality", "Texture quality; no reader of it was found.", 0x4d4, Kind::I32, QUALITY, When::Now),
    untested("volumetrics_quality", "Volumetrics quality", "Quality of volumetric effects (fog, light shafts). Higher levels cost fps.", 0x4d8, Kind::I32, QUALITY, When::Now),
    untested("water_quality", "Water quality", "Quality of water.", 0x4dc, Kind::I32, QUALITY, When::Now),
    untested("async_compute_enabled", "Asynchronous compute", "Lets the title run work on its asynchronous compute queue.", 0x4f0, Kind::Bool, SWITCH, When::Now),
    untested("alpha_transmission", "Light through thin surfaces", "Quality of light through thin surfaces (leaves, cloth).", 0x4f4, Kind::I32, QUALITY, When::Now),
    untested("bvh_quality", "Ray-tracing structure quality", "Quality of the ray-tracing structures.", 0x4f8, Kind::I32, QUALITY, When::Now),
    untested("damage_models_enabled", "Damage models", "Damage models of vehicles and objects.", 0x4fc, Kind::Bool, SWITCH, When::Now),
    untested("decal_quality", "Decal quality", "Quality of decals.", 0x500, Kind::I32, QUALITY, When::Now),
    untested("decoration_resolution_shift", "Decoration texture shift", "Resolution of decoration textures, as a power-of-two shift down.", 0x504, Kind::I32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)], When::Reset),
    untested("deepsurface_quality", "Deep surface quality", "Quality of deep surfaces (snow, mud, sand that deforms).", 0x508, Kind::I32, QUALITY, When::Reset),
    untested("directional_screen_space_shadow_quality", "Sun screen-space shadows", "Quality of the sun's screen-space shadows.", 0x50c, Kind::F32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)], When::Now),
    untested("fur_display_quality", "Fur display quality", "Quality of fur.", 0x514, Kind::I32, QUALITY, When::Now),
    untested("grass_lod", "Grass detail distance", "Distance scale of grass detail.", 0x518, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("0.8", 0.8), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("hair_gpu_memory_budget", "Hair memory budget", "Memory budget of hair on the card.", 0x51c, Kind::I32, QUALITY, When::Now),
    // hairQuality, of the graphics part. The title's apply (+0x2243767) gives it, with the simulation's
    // level, to +0x59D8FC0, which picks a value from a table by it (-1, 0, 1, 1.25 for levels 0 to 3) and
    // sets a flag at level 3 alone. (The place: VIctory-Hydra, by way of Victory Fidelity 47f6c7d.)
    untested("hair_quality", "Hair quality", "Quality of hair, separate from its simulation and memory budget. What it changes in the picture is not known yet.", 0x4b0, Kind::I32, QUALITY, When::Now),
    untested("hair_simulation_quality", "Hair simulation quality", "Quality of the hair simulation.", 0x520, Kind::I32, QUALITY, When::Now),
    untested("lod_scale", "Object detail distance", "Distance scale of object detail.", 0x524, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("tex_lod_scale_global", "Texture distance, all", "Texture detail distance scale, all textures.", 0x528, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("tex_lod_scale_mat_high", "Texture distance, high mat.", "Texture detail distance scale, high-detail materials.", 0x52c, Kind::F32, &[c("0.0625", 0.0625), c("0.125", 0.125), c("0.1875", 0.1875), c("0.25", 0.25), c("0.375", 0.375), c("0.5", 0.5), c("1", 1.0)], When::Now),
    untested("tex_lod_scale_mat_med", "Texture distance, medium mat.", "Texture detail distance scale, medium-detail materials.", 0x530, Kind::F32, &[c("0.125", 0.125), c("0.25", 0.25), c("0.375", 0.375), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("2", 2.0)], When::Now),
    untested("tex_lod_scale_mat_low", "Texture distance, low mat.", "Texture detail distance scale, low-detail materials.", 0x534, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("tex_lod_scale_buildings", "Texture distance, buildings", "Texture detail distance scale, buildings.", 0x538, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("tex_lod_scale_objects", "Texture distance, objects", "Texture detail distance scale, objects.", 0x53c, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("tex_lod_scale_hd", "Texture distance, HD models", "Texture detail distance scale, high-detail models.", 0x540, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("tex_lod_scale_orphan_hd", "Texture distance, lone HD", "Texture detail distance scale, high-detail models without a parent.", 0x544, Kind::F32, &[c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("tex_lod_scale_lod", "Texture distance, distant", "Texture detail distance scale, distant models.", 0x548, Kind::F32, &[c("0.5", 0.5), c("1", 1.0), c("1.5", 1.5), c("2", 2.0), c("3", 3.0), c("4", 4.0), c("8", 8.0)], When::Now),
    untested("tex_lod_scale_slod1", "Texture distance, far 1", "Texture detail distance scale, far models, level 1.", 0x54c, Kind::F32, &[c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0), c("6", 6.0), c("8", 8.0), c("16", 16.0)], When::Now),
    untested("tex_lod_scale_slod2", "Texture distance, far 2", "Texture detail distance scale, far models, level 2.", 0x550, Kind::F32, &[c("2", 2.0), c("4", 4.0), c("6", 6.0), c("8", 8.0), c("12", 12.0), c("16", 16.0), c("32", 32.0)], When::Now),
    untested("tex_lod_scale_slod3", "Texture distance, far 3", "Texture detail distance scale, far models, level 3.", 0x554, Kind::F32, &[c("4", 4.0), c("8", 8.0), c("12", 12.0), c("16", 16.0), c("24", 24.0), c("32", 32.0), c("64", 64.0)], When::Now),
    untested("tex_lod_scale_slod4", "Texture distance, far 4", "Texture detail distance scale, far models, level 4.", 0x558, Kind::F32, &[c("8", 8.0), c("16", 16.0), c("24", 24.0), c("32", 32.0), c("48", 48.0), c("64", 64.0), c("128", 128.0)], When::Now),
    untested("small_cull_threshold", "Small object cull size", "Size under which small objects are not drawn.", 0x55c, Kind::F32, &[c("0", 0.0), c("0.5", 0.5), c("1", 1.0), c("2", 2.0), c("4", 4.0)], When::Now),
    untested("max_tex_upgrades_per_frame", "Texture upgrades a frame", "Texture detail upgrades the streamer makes a frame at most.", 0x560, Kind::I32, &[c("1", 1.0), c("2", 2.0), c("5", 5.0), c("10", 10.0), c("20", 20.0), c("40", 40.0)], When::Now),
    untested("texture_streaming_quality", "Texture streaming quality", "Quality of texture streaming.", 0x564, Kind::I32, QUALITY, When::Now),
    untested("lens_flares_screen_res_div_exponent", "Lens flare resolution shift", "Resolution of lens flares, as a power-of-two division of the screen.", 0x568, Kind::I32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0)], When::Now),
    untested("particle_lighting_quality", "Particle lighting quality", "Quality of the lighting of particles.", 0x578, Kind::I32, QUALITY, When::Reset),
    untested("ped_max_texture_quality", "People texture limit", "Highest texture quality of people.", 0x57c, Kind::I32, QUALITY, When::Now),
    untested("ped_prop_max_texture_quality", "People props texture limit", "Highest texture quality of people's props.", 0x580, Kind::I32, QUALITY, When::Now),
    untested("pom_quality", "Parallax occlusion quality", "Quality of parallax occlusion mapping.", 0x584, Kind::I32, QUALITY, When::Now),
    untested("rt_directional_shadows", "Ray-traced sun shadows", "Ray-traced shadows of the sun.", 0x588, Kind::I32, QUALITY, When::Now),
    untested("rt_local_shadows", "Ray-traced local shadows", "Ray-traced shadows of local lights.", 0x58c, Kind::I32, QUALITY, When::Start("the title makes room for these shadows once, at start")),
    untested("rt_lod_light_shadows", "Ray-traced distant lights", "Ray-traced shadows of distant lights.", 0x590, Kind::Bool, SWITCH, When::Now),
    untested("rt_dynamic_shadows", "Ray-traced moving shadows", "Ray-traced shadows of moving objects.", 0x591, Kind::Bool, SWITCH, When::Now),
    untested("shadow_alpha_shadow_quality", "See-through shadow quality", "Quality of shadows of see-through surfaces.", 0x59c, Kind::I32, QUALITY, When::Now),
    untested("shadow_alpha_tinted_shadows", "Tinted see-through shadows", "Tinted shadows of see-through surfaces.", 0x5a0, Kind::Bool, SWITCH, When::Now),
    untested("shadow_grass_shadows", "Grass shadows", "Quality of grass shadows.", 0x5a4, Kind::I32, QUALITY, When::Now),
    untested("shadow_long_shadows", "Long shadows", "Long shadows.", 0x5a8, Kind::Bool, SWITCH, When::Now),
    untested("shadow_particle_shadows", "Particle shadows", "Shadows of particles.", 0x5a9, Kind::Bool, SWITCH, When::Now),
    untested("shadow_soft_shadows", "Soft shadows", "Soft shadows.", 0x5ac, Kind::I32, QUALITY, When::Reset),
    untested("sharpen_intensity", "Sharpening strength (adv.)", "A second sharpening strength, of the advanced part; no reader of it was found.", 0x5b4, Kind::F32, &[c("0", 0.0), c("0.25", 0.25), c("0.5", 0.5), c("0.75", 0.75), c("1", 1.0), c("1.25", 1.25), c("1.5", 1.5), c("2", 2.0)], When::Now),
    untested("ssro_sample_count", "Screen-space samples", "Samples of the screen-space reflection and occlusion.", 0x5b8, Kind::I32, &[c("1", 1.0), c("2", 2.0), c("4", 4.0), c("8", 8.0)], When::Now),
    // terrainQuality: this build's apply (+0x224375C) stores it in a global (+0x84DB78C) with two more
    // readers. (Named by OverkillLabs3's list of the PS5 build's settings, by way of Fidelity 47f6c7d.)
    untested("terrain_quality", "Terrain quality", "Quality of the terrain. What it changes in the picture is not known yet.", 0x5bc, Kind::I32, QUALITY, When::Now),
    untested("transfer_queues_enabled", "Transfer queues", "Lets the title use its transfer queues.", 0x5c4, Kind::Bool, SWITCH, When::Now),
    untested("tree_quality", "Tree quality", "Quality of trees.", 0x5c8, Kind::I32, QUALITY, When::Now),
    untested("tree_tessellation_enabled", "Tree tessellation", "Tessellation of trees.", 0x5cc, Kind::Bool, SWITCH, When::Now),
    untested("imposter_quality", "Imposter quality", "Quality of imposters (flat stand-ins for distant objects).", 0x5d0, Kind::I32, QUALITY, When::Now),
    untested("vehicle_lod_bias", "Vehicle detail bias", "Detail bias of vehicles.", 0x5d4, Kind::F32, &[c("-1", -1.0), c("-0.5", -0.5), c("0", 0.0), c("0.5", 0.5), c("1", 1.0)], When::Now),
    untested("vehicle_max_texture_quality", "Vehicle texture limit", "Highest texture quality of vehicles.", 0x5d8, Kind::I32, QUALITY, When::Now),
    untested("vehicle_hd_count", "High-detail vehicles", "Vehicles in high detail at once.", 0x5dc, Kind::I32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0), c("4", 4.0), c("6", 6.0), c("8", 8.0)], When::Now),
    untested("volumetrics_lighting_quality", "Volumetric lighting quality", "Quality of the lighting of volumetric effects. Higher levels cost fps.", 0x5e0, Kind::I32, QUALITY, When::Reset),
    untested("volumetrics_raymarch_resolution_unclamped", "Volumetric full resolution", "Ray marching of volumetric effects at an unclamped resolution. Very heavy: it can cost a lot of fps.", 0x5e8, Kind::Bool, SWITCH, When::Reset),
    untested("water_lighting_quality", "Water lighting quality", "Quality of the lighting of water.", 0x5ec, Kind::I32, QUALITY, When::Reset),
    untested("water_reflection_res_x", "Water reflection width", "Width of the water reflection.", 0x5f0, Kind::I32, &[c("256", 256.0), c("512", 512.0), c("1024", 1024.0), c("2048", 2048.0)], When::Now),
    untested("water_reflection_res_y", "Water reflection height", "Height of the water reflection.", 0x5f4, Kind::I32, &[c("128", 128.0), c("256", 256.0), c("512", 512.0), c("1024", 1024.0)], When::Now),
    untested("water_reflection_ssr", "Water screen-space reflection", "Screen-space reflections on water.", 0x5f8, Kind::Bool, SWITCH, When::Now),
    untested("water_simulation_quality", "Water simulation quality", "Quality of the water simulation.", 0x604, Kind::I32, QUALITY, When::Reset),
    untested("water_surface_wave_sim_quality", "Water wave simulation", "Quality of the water surface wave simulation.", 0x608, Kind::I32, QUALITY, When::Now),
    untested("water_tessellation_quality", "Water tessellation", "Tessellation of water.", 0x60c, Kind::I32, QUALITY, When::Now),
    untested("weapon_max_texture_quality", "Weapon texture limit", "Highest texture quality of weapons.", 0x610, Kind::I32, QUALITY, When::Now),
    untested("world_height_shadow_quality", "Height-map shadow quality", "Quality of the world height-map shadows.", 0x614, Kind::F32, &[c("0", 0.0), c("1", 1.0), c("2", 2.0), c("3", 3.0)], When::Now),
    untested("map_msaa", "Map multisampling", "Multisampling of the map.", 0x618, Kind::Bool, SWITCH, When::Now),
    untested("vrs_enabled", "Variable-rate shading", "Variable-rate shading.", 0x619, Kind::Bool, SWITCH, When::Now),
    untested("timecycle_quality", "Time-of-day quality", "Quality of the time-of-day effects.", 0x61c, Kind::I32, QUALITY, When::Now),
    untested("manual_mip_bias", "Texture level bias", "Texture level bias added by hand (below 0 sharper, above 0 blurrier).", 0x620, Kind::F32, &[c("-2", -2.0), c("-1.5", -1.5), c("-1", -1.0), c("-0.5", -0.5), c("0", 0.0), c("0.5", 0.5), c("1", 1.0)], When::Now),
];

#[cfg(test)]
mod tests {
    use super::*;

    /// The hair's and the terrain's own levels: a dword each, in a place of the block no other option
    /// has, and the title's value where the player picks none.
    #[test]
    fn hair_and_terrain_quality_are_options_at_fields_of_their_own() {
        for (key, at) in [("hair_quality", 0x4b0), ("terrain_quality", 0x5bc)] {
            let s = SETTINGS.iter().find(|s| s.key == key).expect("the option");
            assert!(matches!(s.target, Target::Field { at: a, kind: Kind::I32 } if a == at), "{key}");
            assert!(s.target.layer_default().is_none(), "{key}");
            for other in SETTINGS.iter().filter(|o| o.key != key) {
                if let Target::Field { at: theirs, kind } = other.target {
                    let size = if matches!(kind, Kind::Bool) { 1 } else { 4 };
                    assert!(theirs + size <= at || at + 4 <= theirs, "{key} lies over {}", other.key);
                }
            }
        }
    }
}
