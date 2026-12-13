-- ClipV on Hyprland / Omarchy.
-- Installed to ~/.config/hypr/clipv.lua and loaded from hyprland.lua.

-- The pop-up is a see-through, screen-sized overlay that draws its own panel
-- at the pointer: no tiling, border, shadow or animation.
o.window({ class = "^local\\.clipv\\.ui$", title = "^ClipV$" }, {
  float = true,
  size = { "monitor_w", "monitor_h" },
  move = { 0, 0 },
  border_size = 0,
  rounding = 0,
  no_shadow = true,
  no_anim = true,
  no_dim = true,
})

-- Its other windows (Settings) are ordinary floating windows.
o.window({ class = "^local\\.clipv\\.ui$" }, { float = true })

-- No extra title bar from Hyprland's title-bar plugin on the overlay.
local function own_frame()
  if hl.plugin and hl.plugin.hyprbars then
    hl.window_rule({ match = { class = "^local\\.clipv\\.ui$", title = "^ClipV$" }, ["hyprbars:no_bar"] = true })
  end
end
own_frame()
hl.on("hyprland.start", own_frame)

-- Super+V: clipboard history (was Omarchy's "Universal paste"; Ctrl+V still
-- pastes, and Omarchy's own clipboard manager stays on Super+Ctrl+V).
o.rebind("SUPER + V", "ClipV clipboard history", "clipv-ui")

-- Keep the pop-up loaded so it opens instantly, and record what is copied.
hl.on("hyprland.start", function()
  hl.exec_cmd("clipv-ui --background")
  hl.exec_cmd("clipv-ui --hypr-watch")
end)
