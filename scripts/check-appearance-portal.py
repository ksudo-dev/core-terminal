#!/usr/bin/env python3
"""Run the GTK appearance regression against an isolated Settings portal."""
import os
import subprocess
import sys

from gi.repository import Gio, GLib

if not os.environ.get("CORE_TERMINAL_TEST_PRIVATE_BUS"):
    raise SystemExit(subprocess.call(["dbus-run-session", "--", "env", "CORE_TERMINAL_TEST_PRIVATE_BUS=1", sys.executable, __file__, *sys.argv[1:]]))

xml = """<node><interface name="org.freedesktop.portal.Settings">
<property name="version" type="u" access="read"/>
<method name="Read"><arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="v" direction="out"/></method>
<method name="ReadAll"><arg type="as" direction="in"/><arg type="a{sa{sv}}" direction="out"/></method>
<method name="SetForTest"><arg type="u" direction="in"/></method>
<signal name="SettingChanged"><arg type="s"/><arg type="s"/><arg type="v"/></signal>
</interface></node>"""
connection = Gio.bus_get_sync(Gio.BusType.SESSION, None)
path = "/org/freedesktop/portal/desktop"
interface = "org.freedesktop.portal.Settings"
namespace = "org.freedesktop.appearance"
preference = 1

def method_call(conn, sender, object_path, iface, method, parameters, invocation):
    global preference
    value = GLib.Variant("u", preference)
    if method == "Read":
        invocation.return_value(GLib.Variant("(v)", (GLib.Variant("v", value),)))
    elif method == "ReadAll":
        invocation.return_value(GLib.Variant("(a{sa{sv}})", ({namespace: {"color-scheme": value}},)))
    elif method == "SetForTest":
        preference = parameters.unpack()[0]
        conn.emit_signal(None, path, interface, "SettingChanged", GLib.Variant("(ssv)", (namespace, "color-scheme", GLib.Variant("u", preference))))
        invocation.return_value(GLib.Variant("()", ()))

connection.register_object(path, Gio.DBusNodeInfo.new_for_xml(xml).interfaces[0], method_call, lambda *args: GLib.Variant("u", 2), None)
connection.call_sync("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "RequestName", GLib.Variant("(su)", ("org.freedesktop.portal.Desktop", 0)), None, Gio.DBusCallFlags.NONE, 2000, None)
command = sys.argv[1:] or ["cargo", "test", "--locked", "portal_subscription_reads_and_follows_host_preferences", "--", "--ignored", "--test-threads=1"]
child = subprocess.Popen(command, env={**os.environ, "CORE_TERMINAL_TEST_PORTAL": "1", "GSETTINGS_BACKEND": "memory", "G_DEBUG": "fatal-criticals"})
loop = GLib.MainLoop()
def poll():
    if child.poll() is None:
        return True
    loop.quit()
    return False
GLib.timeout_add(50, poll)
loop.run()
raise SystemExit(child.returncode)
