-- Config of the isolated test compositor. NEST_EXTRA may name another Lua file to load.
hl.monitor({ output = "", mode = "1920x1080@60", position = "auto", scale = tonumber(os.getenv("NEST_SCALE") or "1") })
hl.config({ misc = { disable_hyprland_logo = true, disable_splash_rendering = true }, animations = { enabled = false } })
local extra = os.getenv("NEST_EXTRA")
if extra and extra ~= "" then dofile(extra) end
