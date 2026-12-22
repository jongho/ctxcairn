// Prints, for each file: the default app and whether the preview app is among those Finder offers.
import AppKit

for path in CommandLine.arguments.dropFirst() {
    let url = URL(fileURLWithPath: path)
    let type = (try? url.resourceValues(forKeys: [.contentTypeKey]))?.contentType?.identifier ?? "?"
    let offered = NSWorkspace.shared.urlsForApplications(toOpen: url).filter { $0.lastPathComponent == "CtxCairn Preview.app" }
    let normal = NSWorkspace.shared.urlForApplication(toOpen: url)?.lastPathComponent ?? "none"
    print("\(url.lastPathComponent)\t\(type)\tdefault=\(normal)\tpreview=\(offered.isEmpty ? "no" : offered.map(\.path).joined(separator: ","))")
}
