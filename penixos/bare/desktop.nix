# PenixOS: Hyprland set up like Omarchy (its keybindings and look, in Tokyo
# Night), with a Waybar top bar, a fuzzel launcher, mako notifications, and
# LibreWolf with web apps. This attrset is the whole system; ./default.nix
# builds it into a bootable image.
pkgs:
let
  inherit (pkgs) lib;

  # Omarchy's web apps, each in its own LibreWolf profile and window.
  webApps = [
    {
      name = "ChatGPT";
      url = "https://chatgpt.com";
      key = "SUPER + SHIFT + A";
    }
    {
      name = "YouTube";
      url = "https://youtube.com/";
      key = "SUPER + SHIFT + Y";
    }
    {
      name = "WhatsApp";
      url = "https://web.whatsapp.com/";
      key = "SUPER + SHIFT + ALT + G";
    }
    {
      name = "Google Messages";
      url = "https://messages.google.com/web/conversations";
      key = "SUPER + SHIFT + CTRL + G";
    }
    {
      name = "Google Photos";
      url = "https://photos.google.com/";
      key = "SUPER + SHIFT + P";
    }
    {
      name = "Google Maps";
      url = "https://maps.google.com/";
      key = "SUPER + SHIFT + S";
    }
    {
      name = "X";
      url = "https://x.com/";
      key = "SUPER + SHIFT + X";
    }
    {
      name = "HEY";
      url = "https://app.hey.com";
      key = "SUPER + SHIFT + E";
    }
    {
      name = "HEY Calendar";
      url = "https://app.hey.com/calendar/weeks/";
      key = "SUPER + SHIFT + C";
    }
  ];
  appId = app: lib.toLower (lib.replaceStrings [ " " ] [ "-" ] app.name);
  webAppCmd = app: "webapp ${appId app} ${app.url}";

  # Tokyo Night, as in Omarchy's default theme.
  c = {
    bg = "1a1b26";
    fg = "a9b1d6";
    bright = "c0caf5";
    dim = "565f89";
    selection = "292e42";
    accent = "7aa2f7";
    red = "f7768e";
    yellow = "e0af68";
  };

  # Hyprland without uwsm (a Python program) and without the PATH wrapper that adds
  # hyprpm's compilers and headers and the GUI dialogs (79 MB).
  hyprland = pkgs.hyprland.override {
    withUWSM = false;
    wrapRuntimeDeps = false;
  };

  # Waybar without the modules this system has no daemons for (PipeWire,
  # PulseAudio, MPD, MPRIS, UPower, tray, cava): 465 MB less.
  waybar = pkgs.waybar.override {
    cavaSupport = false;
    enableManpages = false;
    gpsSupport = false;
    jackSupport = false;
    mangoSupport = false;
    mpdSupport = false;
    mprisSupport = false;
    niriSupport = false;
    pipewireSupport = false;
    pulseSupport = false;
    runTests = false;
    sndioSupport = false;
    traySupport = false;
    umbrielSupport = false;
    upowerSupport = false;
    wireplumberSupport = false;
    wwanSupport = false;
  };

  # fuzzel without SVG icons (they are off in its config): no resvg, 43 MB less.
  fuzzel = pkgs.fuzzel.override { svgSupport = false; };

  # amixer for the volume keys, without the PipeWire and ffmpeg ALSA plugins.
  alsa-utils = pkgs.alsa-utils.override {
    withPipewireLib = false;
    alsa-plugins = pkgs.runCommand "no-alsa-plugins" { } "mkdir -p $out/lib/alsa-lib";
  };

  # uBlock Origin from the store: LibreWolf's policy would download it into
  # every new profile, and /home starts empty on each boot.
  ublock = pkgs.fetchurl {
    url = "https://addons.mozilla.org/firefox/downloads/file/5316374/ublock_origin-1.77.4.xpi";
    hash = "sha256-X/1SuGPVoCpjlCPpAlL3p/iGbFWZ42CXD00fad/Et0o=";
  };

  # linux-firmware (2 GB) without server NICs, phone and SoC blobs, NVIDIA GSP
  # (nouveau on Turing and newer), cameras, and all but the two newest numbered
  # API versions of each Intel Wi-Fi chip. Copied, so linux-firmware itself is not in the image.
  firmware = pkgs.runCommand "penixos-firmware" { } ''
    src=${pkgs.linux-firmware}/lib/firmware
    mkdir -p $out/lib && cp -r $src $out/lib/firmware && chmod -R u+w $out
    cd $out/lib/firmware
    rm -rf qcom netronome mellanox mrvl qed dpaa2 liquidio cxgb4 bnx2x nvidia amdnpu amlogic arm nxp \
      intel/ice intel/qat intel/ipu intel/vpu ql2* phanfw.bin
    rm -r intel/iwlwifi && cp -rL $src/intel/iwlwifi intel/ && chmod -R u+w intel/iwlwifi
    # No globs here: the builder shell has nullglob on, and an unmatched glob would hand ls no arguments.
    cd intel/iwlwifi
    for chip in $(ls | grep -E -- '-[0-9]+\.ucode$' | sed -E 's/-[0-9]+\.ucode$//' | sort -u); do
      ls | grep -E "^$chip-[0-9]+\.ucode$" | sort -V | head -n -2 | xargs -r rm --
    done
    cd ../..
    find . -xtype l -delete
  '';

  # LibreWolf with its hardened prefs and policies, but only the runtime
  # libraries this system uses. The stock wrapper also loads ffmpeg (H.264 and
  # AAC; VP9, AV1 and Opus are built in), PipeWire, PulseAudio, CUPS, JACK,
  # sndio and speech-dispatcher, and puts xdg-utils (Perl) on PATH: ~500 MB.
  librewolf =
    (
      (pkgs.wrapFirefox.override {
        xdg-utils = pkgs.xdg-utils // {
          meta.broken = true;
        };
      })
        pkgs.librewolf-unwrapped
        {
          inherit (pkgs.librewolf-unwrapped) extraPrefsFiles extraPoliciesFiles;
          libName = "librewolf";
          extraPolicies.ExtensionSettings."uBlock0@raymondhill.net".install_url = "file://${ublock}";
        }
    ).overrideAttrs
      {
        libs = lib.makeLibraryPath (
          with pkgs;
          [
            libglvnd
            libgbm
            libva
            vulkan-loader
            udev
            libnotify
            pciutils
          ]
        );
        gtk_modules = [ ];
      };

  # A web app profile shows the page alone and stays signed in when closed.
  webAppUserJs = pkgs.writeText "user.js" ''
    user_pref("toolkit.legacyUserProfileCustomizations.stylesheets", true);
    user_pref("privacy.sanitize.sanitizeOnShutdown", false);
  '';
  webAppCss = pkgs.writeText "userChrome.css" ''
    #TabsToolbar, #nav-bar, #PersonalToolbar, #titlebar { visibility: collapse !important; }
  '';

  tools = [
    # webapp ID URL: a LibreWolf window with no browser bars, in a profile of
    # its own (own logins, Hyprland class ID).
    (pkgs.writeShellScriptBin "webapp" ''
      dir=$HOME/.local/share/webapps/$1
      if [ ! -e "$dir/user.js" ]; then
        mkdir -p "$dir/chrome"
        cp ${webAppUserJs} "$dir/user.js"
        cp ${webAppCss} "$dir/chrome/userChrome.css"
      fi
      exec librewolf --profile "$dir" --name "$1" --new-window "$2"
    '')
    (pkgs.writeShellScriptBin "system-menu" ''
      case $(printf 'Suspend\nRestart\nShut down\nLog out\n' | fuzzel --dmenu --lines 4 --prompt 'System  ') in
      Suspend) echo suspend >/run/power ;;
      Restart) echo reboot >/run/power ;;
      'Shut down') echo poweroff >/run/power ;;
      'Log out') hyprctl dispatch 'hl.dsp.exit()' ;;
      esac
    '')
    # screenshot [full]: a region (or the whole screen) to ~/Pictures.
    (pkgs.writeShellScriptBin "screenshot" ''
      mkdir -p ~/Pictures
      file=~/Pictures/screenshot-$(date +%Y-%m-%d_%H-%M-%S).png
      if [ "$1" = full ]; then grim "$file"; else region=$(slurp) && grim -g "$region" "$file"; fi &&
        notify-send "Screenshot saved" "$file"
    '')
    # brightness +5 / -5: change every backlight by that many percent.
    (pkgs.writeShellScriptBin "brightness" ''
      for b in /sys/class/backlight/*; do
        [ -w "$b/brightness" ] || continue
        max=$(cat "$b/max_brightness")
        new=$(($(cat "$b/brightness") + max * $1 / 100))
        [ $new -lt 1 ] && new=1
        [ $new -gt $max ] && new=$max
        echo $new >"$b/brightness"
      done
    '')
    (pkgs.writeTextDir "lib/udev/rules.d/90-backlight.rules" ''
      ACTION=="add", SUBSYSTEM=="backlight", RUN+="${pkgs.coreutils}/bin/chgrp video /sys/class/backlight/%k/brightness", RUN+="${pkgs.coreutils}/bin/chmod g+w /sys/class/backlight/%k/brightness"
    '')
  ]
  ++ map (
    app:
    pkgs.makeDesktopItem {
      name = appId app;
      desktopName = app.name;
      exec = webAppCmd app;
      startupWMClass = appId app;
    }
  ) webApps;

  # Root side of the system menu: the session writes poweroff, reboot or suspend here.
  power = pkgs.writeScript "power" ''
    #!${pkgs.busybox}/bin/sh
    export PATH=${pkgs.busybox}/bin
    rm -f /run/power
    mkfifo -m 620 /run/power
    chgrp wheel /run/power
    while read -r cmd </run/power; do
      case $cmd in
      poweroff | reboot) $cmd ;;
      suspend) echo mem >/sys/power/state ;;
      esac
    done
  '';

  waybarConfig = pkgs.writeText "waybar.json" (
    builtins.toJSON {
      layer = "top";
      position = "top";
      height = 26;
      modules-left = [ "hyprland/workspaces" ];
      modules-center = [ "clock" ];
      modules-right = [
        "network"
        "cpu"
        "battery"
      ];
      "hyprland/workspaces" = {
        on-click = "activate";
        format = "{name}";
        persistent-workspaces."*" = 5;
      };
      clock = {
        format = "{:%A %H:%M}";
        format-alt = "{:%d %B W%V %Y}";
        tooltip = false;
      };
      network = {
        format-icons = [
          "󰤯"
          "󰤟"
          "󰤢"
          "󰤥"
          "󰤨"
        ];
        format-wifi = "{icon}";
        format-ethernet = "󰀂";
        format-disconnected = "󰤮";
        tooltip-format-wifi = "{essid} ({signalStrength}%)";
        tooltip-format-ethernet = "{ifname}";
        on-click = "foot -a impala impala";
      };
      cpu = {
        format = "󰍛";
        on-click = "foot -a btop btop";
      };
      battery = {
        format = "{capacity}% {icon}";
        format-charging = "{capacity}% 󰂄";
        format-icons = [
          "󰁺"
          "󰁼"
          "󰁾"
          "󰂀"
          "󰂂"
          "󰁹"
        ];
        states = {
          warning = 20;
          critical = 10;
        };
      };
    }
  );
  waybarStyle = pkgs.writeText "waybar.css" ''
    * { font-family: "JetBrains Mono", "Symbols Nerd Font"; font-size: 12px; border: none; border-radius: 0; min-height: 0; }
    window#waybar { background: #${c.bg}; color: #${c.fg}; }
    #workspaces button { padding: 0 6px; color: #${c.dim}; background: transparent; box-shadow: none; }
    #workspaces button.active { color: #${c.accent}; }
    #clock, #network, #cpu, #battery { padding: 0 10px; }
    #battery.warning { color: #${c.yellow}; }
    #battery.critical:not(.charging) { color: #${c.red}; }
  '';
  makoConfig = pkgs.writeText "mako" ''
    font=JetBrains Mono 11
    width=420
    padding=10
    border-size=2
    border-radius=0
    outer-margin=20
    anchor=top-right
    default-timeout=5000
    background-color=#${c.bg}
    text-color=#${c.fg}
    border-color=#${c.accent}
  '';

  hyprlandConf = pkgs.writeText "hyprland.lua" ''
    -- Omarchy's defaults (look and feel, input, keybindings), on PenixOS's tools:
    -- fuzzel for menus, mako for notifications, Waybar for the bar.

    hl.monitor({ output = "", mode = "preferred", position = "auto", scale = "auto" })

    hl.env("XCURSOR_THEME", "Adwaita")
    hl.env("XCURSOR_SIZE", "24")
    hl.env("HYPRCURSOR_SIZE", "24")
    hl.env("GTK_THEME", "Adwaita:dark")
    hl.env("GDK_BACKEND", "wayland,x11,*")
    hl.env("MOZ_ENABLE_WAYLAND", "1")
    hl.env("XDG_SESSION_TYPE", "wayland")
    hl.env("XDG_CURRENT_DESKTOP", "Hyprland")

    hl.on("hyprland.start", function()
      hl.exec_cmd("waybar -c ${waybarConfig} -s ${waybarStyle}")
      hl.exec_cmd("mako -c ${makoConfig}")
      hl.exec_cmd("amixer -q sset Master 50% unmute")
      -- Seconds since the kernel started (firmware not included), shown so every boot is timed.
      local uptime = io.open("/proc/uptime"):read("n")
      local boot_file = io.open("/run/penix/boot")
      local boot = boot_file and boot_file:read("l") or ""
      if boot_file then boot_file:close() end
      local note = ({ first = " (first boot)", ram = " (no room on the disk: nothing is kept)" })[boot] or ""
      hl.notification.create({ text = string.format("PenixOS ready in %.1f s%s. SUPER + K lists the keybindings.", uptime, note), timeout = 10000 })
    end)

    local active_border = "rgb(${c.accent})"
    local inactive_border = "rgba(595959aa)"
    hl.config({
      general = {
        gaps_in = 5,
        gaps_out = 10,
        border_size = 2,
        col = { active_border = active_border, inactive_border = inactive_border },
        resize_on_border = true,
        extend_border_grab_area = 8,
        hover_icon_on_border = true,
        layout = "dwindle",
      },
      decoration = { rounding = 0, shadow = { enabled = false }, blur = { enabled = false } },
      group = { col = { border_active = active_border, border_inactive = inactive_border } },
      animations = { enabled = true },
      dwindle = { preserve_split = true, force_split = 2 },
      misc = {
        disable_hyprland_logo = true,
        disable_splash_rendering = true,
        background_color = "rgb(${c.bg})",
        disable_scale_notification = true,
        focus_on_activate = true,
        -- busybox init restarts the session, and the dialogs it warns about are left out.
        disable_watchdog_warning = true,
        disable_hyprland_guiutils_check = true,
        key_press_enables_dpms = true,
        mouse_move_enables_dpms = true,
      },
      cursor = { hide_on_key_press = true, warp_on_change_workspace = 1 },
      binds = { hide_special_on_workspace_change = true },
      input = {
        kb_layout = "us",
        follow_mouse = 1,
        repeat_rate = 40,
        repeat_delay = 250,
        numlock_by_default = true,
        touchpad = { natural_scroll = false, clickfinger_behavior = true, scroll_factor = 0.4 },
      },
      ecosystem = { no_update_news = true, no_donation_nag = true },
    })

    hl.curve("easeOutQuint", { type = "bezier", points = { { 0.23, 1 }, { 0.32, 1 } } })
    hl.curve("linear", { type = "bezier", points = { { 0, 0 }, { 1, 1 } } })
    hl.curve("almostLinear", { type = "bezier", points = { { 0.5, 0.5 }, { 0.75, 1.0 } } })
    hl.curve("quick", { type = "bezier", points = { { 0.15, 0 }, { 0.1, 1 } } })
    hl.animation({ leaf = "global", enabled = true, speed = 10, bezier = "default" })
    hl.animation({ leaf = "border", enabled = true, speed = 5.39, bezier = "easeOutQuint" })
    hl.animation({ leaf = "windows", enabled = true, speed = 3.79, bezier = "easeOutQuint" })
    hl.animation({ leaf = "windowsIn", enabled = true, speed = 4.1, bezier = "easeOutQuint", style = "popin 87%" })
    hl.animation({ leaf = "windowsOut", enabled = true, speed = 1.49, bezier = "linear", style = "popin 87%" })
    hl.animation({ leaf = "fadeIn", enabled = true, speed = 1.73, bezier = "almostLinear" })
    hl.animation({ leaf = "fadeOut", enabled = true, speed = 1.46, bezier = "almostLinear" })
    hl.animation({ leaf = "fade", enabled = true, speed = 3.03, bezier = "quick" })
    hl.animation({ leaf = "layers", enabled = true, speed = 3.81, bezier = "easeOutQuint" })
    hl.animation({ leaf = "layersIn", enabled = true, speed = 4, bezier = "easeOutQuint", style = "fade" })
    hl.animation({ leaf = "layersOut", enabled = true, speed = 1.5, bezier = "linear", style = "fade" })
    hl.animation({ leaf = "workspaces", enabled = false })

    hl.window_rule({ name = "suppress-maximize", match = { class = ".*" }, suppress_event = "maximize" })
    hl.window_rule({ name = "floating-tools", match = { class = "(btop|impala)" }, float = true, center = true })

    -- Every binding goes through bind(), which also lists it for SUPER + K.
    local listed = {}
    local function bind(keys, description, action, opts)
      if type(action) == "string" then action = hl.dsp.exec_cmd(action) end
      opts = opts or {}
      opts.description = description
      hl.bind(keys, action, opts)
      listed[#listed + 1] = string.format("%-28s %s", keys, description)
    end
    local hw = { locked = true, repeating = true }

    bind("SUPER + RETURN", "Terminal", "foot")
    bind("SUPER + SHIFT + RETURN", "Browser", "librewolf")
    bind("SUPER + SHIFT + B", "Browser", "librewolf")
    bind("SUPER + SHIFT + ALT + B", "Browser (private)", "librewolf --private-window")
    bind("SUPER + SHIFT + T", "Activity", "foot -a btop btop")
    ${lib.concatMapStrings (app: ''
      bind("${app.key}", "${app.name}", "${webAppCmd app}")
    '') webApps}
    bind("SUPER + SPACE", "Apps", "fuzzel")
    bind("SUPER + ALT + SPACE", "Apps", "fuzzel")
    bind("SUPER + ESCAPE", "System menu", "system-menu")
    bind("XF86PowerOff", "System menu", "system-menu", { locked = true })
    bind("SUPER + K", "Keybindings", "fuzzel --dmenu --width 60 --lines 30 --prompt 'Keys  ' <$XDG_RUNTIME_DIR/keybindings")
    bind("SUPER + SHIFT + SPACE", "Toggle top bar", "pkill -SIGUSR1 waybar")
    bind("SUPER + comma", "Dismiss last notification", "makoctl dismiss")
    bind("SUPER + SHIFT + comma", "Dismiss all notifications", "makoctl dismiss --all")
    bind("PRINT", "Screenshot", "screenshot")
    bind("SHIFT + PRINT", "Screenshot (full screen)", "screenshot full")
    bind("SUPER + CTRL + N", "Network", "foot -a impala impala")

    bind("SUPER + W", "Close window", hl.dsp.window.close())
    bind("SUPER + Q", "Close window", hl.dsp.window.close())
    bind("SUPER + J", "Toggle window split", hl.dsp.layout("togglesplit"))
    bind("SUPER + P", "Pseudo window", hl.dsp.window.pseudo())
    bind("SUPER + T", "Toggle window floating/tiling", hl.dsp.window.float({ action = "toggle" }))
    bind("SUPER + F", "Full screen", hl.dsp.window.fullscreen({ mode = "fullscreen" }))
    bind("SUPER + ALT + F", "Full width", hl.dsp.window.fullscreen({ mode = "maximized" }))

    for key, dir in pairs({ LEFT = "l", RIGHT = "r", UP = "u", DOWN = "d" }) do
      bind("SUPER + " .. key, "Focus window " .. dir, hl.dsp.focus({ direction = dir }))
      bind("SUPER + SHIFT + " .. key, "Swap window " .. dir, hl.dsp.window.swap({ direction = dir }))
      bind("SUPER + ALT + " .. key, "Move window into group " .. dir, hl.dsp.window.move({ into_group = dir }))
    end

    -- code:10-19 are the 1-0 keys on any layout.
    for ws = 1, 10 do
      local key = "code:" .. (ws + 9)
      bind("SUPER + " .. key, "Switch to workspace " .. ws, hl.dsp.focus({ workspace = ws }))
      bind("SUPER + SHIFT + " .. key, "Move window to workspace " .. ws, hl.dsp.window.move({ workspace = ws }))
      bind("SUPER + SHIFT + ALT + " .. key, "Move window silently to workspace " .. ws, hl.dsp.window.move({ workspace = ws, follow = false }))
    end

    bind("SUPER + S", "Toggle scratchpad", hl.dsp.workspace.toggle_special("scratchpad"))
    bind("SUPER + ALT + S", "Move window to scratchpad", hl.dsp.window.move({ workspace = "special:scratchpad", follow = false }))
    bind("SUPER + TAB", "Next workspace", hl.dsp.focus({ workspace = "m+1" }))
    bind("SUPER + SHIFT + TAB", "Previous workspace", hl.dsp.focus({ workspace = "m-1" }))
    bind("SUPER + CTRL + TAB", "Former workspace", hl.dsp.focus({ workspace = "previous_per_monitor" }))
    bind("ALT + TAB", "Focus next window", hl.dsp.window.cycle_next())
    bind("ALT + SHIFT + TAB", "Focus previous window", hl.dsp.window.cycle_next({ next = false }))

    -- code:20 and code:21 are the minus and equals keys.
    bind("SUPER + code:20", "Expand window left", hl.dsp.window.resize({ x = -100, y = 0, relative = true }))
    bind("SUPER + code:21", "Shrink window left", hl.dsp.window.resize({ x = 100, y = 0, relative = true }))
    bind("SUPER + SHIFT + code:20", "Shrink window up", hl.dsp.window.resize({ x = 0, y = -100, relative = true }))
    bind("SUPER + SHIFT + code:21", "Expand window down", hl.dsp.window.resize({ x = 0, y = 100, relative = true }))

    bind("SUPER + mouse_down", "Next workspace", hl.dsp.focus({ workspace = "m+1" }))
    bind("SUPER + mouse_up", "Previous workspace", hl.dsp.focus({ workspace = "m-1" }))
    bind("SUPER + mouse:272", "Move window", hl.dsp.window.drag(), { mouse = true })
    bind("SUPER + mouse:273", "Resize window", hl.dsp.window.resize(), { mouse = true })

    bind("SUPER + G", "Toggle window grouping", hl.dsp.group.toggle())
    bind("SUPER + ALT + G", "Move window out of group", hl.dsp.window.move({ out_of_group = true }))
    bind("SUPER + ALT + TAB", "Next window in group", hl.dsp.group.next())
    bind("SUPER + ALT + SHIFT + TAB", "Previous window in group", hl.dsp.group.prev())

    bind("XF86AudioRaiseVolume", "Volume up", "amixer -q sset Master 5%+ unmute", hw)
    bind("XF86AudioLowerVolume", "Volume down", "amixer -q sset Master 5%-", hw)
    bind("XF86AudioMute", "Mute", "amixer -q sset Master toggle", { locked = true })
    bind("XF86MonBrightnessUp", "Brightness up", "brightness +5", hw)
    bind("XF86MonBrightnessDown", "Brightness down", "brightness -5", hw)

    local file = io.open(os.getenv("XDG_RUNTIME_DIR") .. "/keybindings", "w")
    if file then
      file:write(table.concat(listed, "\n"), "\n")
      file:close()
    end
  '';
in
{
  kernel = pkgs.linuxPackages_latest.kernel;
  firmware = [
    firmware
    pkgs.wireless-regdb
  ];
  # The last console is /dev/console, where userspace's boot text goes: the
  # serial port, not the screen. loglevel=3 keeps kernel warnings off the screen too.
  # Only an existing serial port works here: with a missing one last, the kernel falls back to the screen.
  cmdline = "console=tty1 console=${
    if pkgs.stdenv.hostPlatform.isx86 then "ttyS0" else "ttyAMA0"
  },115200 quiet loglevel=3 vt.global_cursor_default=0";
  splash = {
    svg = ../../site/favicon.svg;
    size = 216;
    background = "08090b";
  };
  timeZone = "UTC";

  packages =
    with pkgs;
    [
      bashInteractive
      coreutils
      findutils
      gnugrep
      gnused
      gawk
      gnutar
      gzip
      less
      procps
      util-linux
      iproute2
      dbus
      iwd
      impala
      curl
      btop
      foot
      hyprland
      waybar
      fuzzel
      mako
      libnotify
      grim
      slurp
      alsa-utils
      adwaita-icon-theme
    ]
    ++ tools;

  nix = pkgs.nix;

  # Fetched the first time they are started (see launcher in ./default.nix).
  onDemand = [ librewolf ];

  # GPU drivers for PCs and VMs only: Intel, AMD, NVIDIA (nouveau), VMware,
  # QEMU (virgl) and the software renderer. No Vulkan drivers: nothing here draws with Vulkan.
  mesa =
    if pkgs.stdenv.hostPlatform.isx86_64 then
      pkgs.mesa.override {
        galliumDrivers = [
          "crocus"
          "i915"
          "iris"
          "llvmpipe"
          "nouveau"
          "r300"
          "r600"
          "radeonsi"
          "svga"
          "virgl"
        ];
        vulkanDrivers = [ ];
        vulkanLayers = [ ];
      }
    else
      pkgs.mesa;
  fonts = with pkgs; [
    jetbrains-mono
    nerd-fonts.symbols-only
    dejavu_fonts
  ];

  # Files under /etc, on top of the base system's.
  etc = {
    "xdg/foot/foot.ini" = ''
      [main]
      font=JetBrains Mono:size=10
      pad=14x14

      [scrollback]
      lines=10000
      multiplier=7.0

      [cursor]
      style=block
      blink=no

      [colors-dark]
      background=${c.bg}
      foreground=${c.fg}
      selection-background=${c.selection}
      selection-foreground=${c.bright}
      regular0=15161e
      regular1=f7768e
      regular2=9ece6a
      regular3=e0af68
      regular4=7aa2f7
      regular5=bb9af7
      regular6=7dcfff
      regular7=a9b1d6
      bright0=414868
      bright1=f7768e
      bright2=9ece6a
      bright3=e0af68
      bright4=7aa2f7
      bright5=bb9af7
      bright6=7dcfff
      bright7=c0caf5
    '';
    "xdg/fuzzel/fuzzel.ini" = ''
      [main]
      font=JetBrains Mono:size=12
      terminal=foot
      icons-enabled=no
      width=40
      lines=12
      horizontal-pad=20
      vertical-pad=14
      inner-pad=6

      [colors]
      background=${c.bg}ff
      text=${c.fg}ff
      prompt=${c.accent}ff
      input=${c.bright}ff
      placeholder=${c.dim}ff
      match=${c.accent}ff
      selection=${c.selection}ff
      selection-text=${c.bright}ff
      selection-match=${c.accent}ff
      border=${c.accent}ff

      [border]
      width=2
      radius=0
    '';
  };

  # Started by init and restarted whenever they exit. Output goes to the console.
  services = {
    seatd = "${pkgs.seatd.bin}/bin/seatd -g video";
    dbus = "${pkgs.dbus}/bin/dbus-daemon --system --nofork --nopidfile";
    iwd = "${pkgs.iwd}/libexec/iwd";
    dhcpcd = "${pkgs.dhcpcd}/bin/dhcpcd -B";
    power = "${power}";
  };

  # Runs on tty1 as this user, restarted when it exits.
  session = {
    user = "penix";
    command = "dbus-run-session --config-file=${pkgs.dbus}/share/dbus-1/session.conf Hyprland --config ${hyprlandConf}";
  };
}
