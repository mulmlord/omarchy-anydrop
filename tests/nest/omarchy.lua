-- The real Omarchy config (layouts, title bars, console, scratchpad), without its services and monitor setup.
for _, m in ipairs({ "autostart", "monitors", "wide-gamut", "input", "software-rendering", "dictation-backend" }) do
  package.preload["default.hypr." .. m] = function() return true end
end
dofile("/usr/share/omarchy/default/hypr/bootstrap.lua")
require("default.hypr.omarchy")
require("default.hypr.toggles")
hl.config({ input = { resolve_binds_by_sym = true, follow_mouse = 1 }, animations = { enabled = os.getenv("NEST_ANIMATIONS") == "1" } })
