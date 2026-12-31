import Cocoa
import ApplicationServices
let a = CommandLine.arguments
func say(_ s: String) { print(s) }
func ax(_ e: AXUIElement, _ k: String) -> CFTypeRef? { var v: CFTypeRef?; return AXUIElementCopyAttributeValue(e, k as CFString, &v) == .success ? v : nil }
func rect(_ e: AXUIElement) -> CGRect { var p = CGPoint.zero, s = CGSize.zero
  if let v = ax(e, "AXPosition") { AXValueGetValue(v as! AXValue, .cgPoint, &p) }
  if let v = ax(e, "AXSize") { AXValueGetValue(v as! AXValue, .cgSize, &s) }
  return CGRect(origin: p, size: s) }
func mouse(_ t: CGEventType, _ p: CGPoint, _ b: CGMouseButton, _ f: CGEventFlags) { let e = CGEvent(mouseEventSource: nil, mouseType: t, mouseCursorPosition: p, mouseButton: b)!; e.flags = f; e.post(tap: .cghidEventTap); usleep(60000) }
let pid = pid_t(a[2])!
let app = AXUIElementCreateApplication(pid)
switch a[1] {
case "wins":
  let all = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as! [[String: Any]]
  var n = 0
  for w in all { n += 1
    let owner = w["kCGWindowOwnerPID"] as! pid_t, layer = w["kCGWindowLayer"] as! Int
    if owner != pid && layer != 0 { continue }
    let b = w["kCGWindowBounds"] as! [String: Any]
    say("   #\(n) \(owner == pid ? "OURS " : "other") \(w["kCGWindowOwnerName"] ?? "") '\(w["kCGWindowName"] ?? "")' layer=\(layer) x=\(b["X"]!) y=\(b["Y"]!) w=\(b["Width"]!) h=\(b["Height"]!)") }
  say("   frontmost app: \(NSWorkspace.shared.frontmostApplication?.localizedName ?? "none"); ours hidden=\(NSRunningApplication(processIdentifier: pid)?.isHidden ?? false) active=\(NSRunningApplication(processIdentifier: pid)?.isActive ?? false)")
case "icon":
  guard let bar = ax(app, "AXExtrasMenuBar"), let kids = ax(bar as! AXUIElement, "AXChildren") as? [AXUIElement], let k = kids.first else { say("no icon; trusted=\(AXIsProcessTrusted())"); exit(1) }
  let r = rect(k); say("\(Int(r.midX)) \(Int(r.midY))")
case "click":
  let p = CGPoint(x: Double(a[3])!, y: Double(a[4])!), how = a.count > 5 ? a[5] : "left"
  mouse(.mouseMoved, p, .left, []); usleep(150000)
  if how == "right" { mouse(.rightMouseDown, p, .right, []); mouse(.rightMouseUp, p, .right, []) }
  else { let f: CGEventFlags = how == "ctrl" ? .maskControl : []; mouse(.leftMouseDown, p, .left, f); mouse(.leftMouseUp, p, .left, f) }
case "key":
  for c in a[3...] { for d in [true, false] { CGEvent(keyboardEventSource: nil, virtualKey: CGKeyCode(c)!, keyDown: d)!.post(tap: .cghidEventTap); usleep(60000) } }
case "close", "full":
  let ws = ax(app, "AXWindows") as? [AXUIElement] ?? []
  for w in ws { if let c = ax(w, "AXCloseButton") {
    if a[1] == "close" { say("   close: \(AXUIElementPerformAction(c as! AXUIElement, "AXPress" as CFString).rawValue)") }
    else if let z = ax(w, "AXFullScreenButton") ?? ax(w, "AXZoomButton") { let r = rect(z as! AXUIElement); say("   fullscreen button at \(r): ");  let q = CGPoint(x: r.midX, y: r.midY); mouse(.mouseMoved, q, .left, []); usleep(300000); mouse(.leftMouseDown, q, .left, []); mouse(.leftMouseUp, q, .left, []); sleep(4); say("   full screen now: \(String(describing: ax(w, "AXFullScreen")))") }; break } }
  if ws.isEmpty { say("   no AX windows") }
default: exit(2) }
