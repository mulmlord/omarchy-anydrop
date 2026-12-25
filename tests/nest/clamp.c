// Clamp registry binds to what the outer (headless sway) compositor offers.
#define _GNU_SOURCE
#include <dlfcn.h>
#include <stdarg.h>
#include <string.h>
#include <stdint.h>
#include <wayland-client-core.h>
#include <wayland-util.h>
struct wl_proxy *wl_proxy_marshal_flags(struct wl_proxy *p, uint32_t op, const struct wl_interface *iface, uint32_t version, uint32_t flags, ...) {
  union wl_argument a[20]; va_list ap; va_start(ap, flags);
  const char *sig = NULL; const char *cls = wl_proxy_get_class(p);
  // the signature lives in the proxy's interface, reachable as its first field (struct wl_object)
  const struct wl_interface *pi = *(const struct wl_interface **)p;
  sig = pi->methods[op].signature; int n = 0;
  for (const char *s = sig; *s; s++) switch (*s) {
    case 'i': a[n++].i = va_arg(ap, int32_t); break;
    case 'u': a[n++].u = va_arg(ap, uint32_t); break;
    case 'f': a[n++].f = va_arg(ap, wl_fixed_t); break;
    case 's': a[n++].s = va_arg(ap, const char *); break;
    case 'o': a[n++].o = va_arg(ap, struct wl_object *); break;
    case 'n': a[n++].o = va_arg(ap, struct wl_object *); break;
    case 'a': a[n++].a = va_arg(ap, struct wl_array *); break;
    case 'h': a[n++].h = va_arg(ap, int32_t); break;
    default: break; }
  va_end(ap);
  if (!strcmp(cls, "wl_registry") && op == 0 && iface && !strcmp(iface->name, "xdg_wm_base") && version > 5) { version = 5; a[2].u = 5; }
  return wl_proxy_marshal_array_flags(p, op, iface, version, flags, a);
}
