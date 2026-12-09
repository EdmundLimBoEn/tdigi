#!/usr/bin/python3
"""Private D-Bus notification service for the desktop smoke test."""
import json
import pathlib
import sys
from gi.repository import Gio, GLib

ready, output = map(pathlib.Path, sys.argv[1:])
xml = '''<node><interface name="org.freedesktop.Notifications">
<method name="Notify"><arg type="s" direction="in"/><arg type="u" direction="in"/>
<arg type="s" direction="in"/><arg type="s" direction="in"/><arg type="s" direction="in"/>
<arg type="as" direction="in"/><arg type="a{sv}" direction="in"/><arg type="i" direction="in"/>
<arg type="u" direction="out"/></method>
<signal name="NotificationClosed"><arg type="u"/><arg type="u"/></signal>
<signal name="ActionInvoked"><arg type="u"/><arg type="s"/></signal>
</interface></node>'''
interface = Gio.DBusNodeInfo.new_for_xml(xml).interfaces[0]
count = 0

def method(connection, sender, path, interface_name, method_name, params, invocation):
    global count
    if method_name == "Notify":
        app, _, _, title, body, _, _, _ = params.unpack()
        count += 1
        with output.open("a", encoding="utf-8") as stream:
            stream.write(json.dumps({"app": app, "title": title, "body": body}) + "\n")
        invocation.return_value(GLib.Variant("(u)", (count,)))

def acquired(connection, name):
    connection.register_object("/org/freedesktop/Notifications", interface, method, None, None)

def named(connection, name):
    ready.touch()

Gio.bus_own_name(Gio.BusType.SESSION, "org.freedesktop.Notifications", Gio.BusNameOwnerFlags.NONE,
                 acquired, named, None)
GLib.MainLoop().run()
