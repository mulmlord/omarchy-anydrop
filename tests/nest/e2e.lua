-- Windows of the end-to-end tests at fixed places.
hl.window_rule({ match = { class = "test.src" }, float = true, size = { 500, 400 }, move = { 1300, 60 } })
hl.window_rule({ match = { class = "term-a" }, float = true, size = { 560, 500 }, move = { 40, 60 } })
hl.window_rule({ match = { class = "term-b" }, float = true, size = { 560, 500 }, move = { 640, 60 } })
hl.window_rule({ match = { class = "xsink" }, float = true, size = { 500, 400 }, move = { 700, 600 } })
hl.window_rule({ match = { class = "test.sink" }, float = true, size = { 500, 400 }, move = { 1300, 560 } })
-- wtype invents its own key codes.
hl.config({ input = { resolve_binds_by_sym = true } })
