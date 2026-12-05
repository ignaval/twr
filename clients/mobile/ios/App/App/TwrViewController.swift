import Capacitor
import UIKit
import WebKit

final class TwrViewController: CAPBridgeViewController {
    private let voice = TwrVoicePlugin()
    private var pageWatch: TwrPageWatch?

    override func capacitorDidLoad() {
        bridge?.registerPluginInstance(TwrTransportPlugin())
        bridge?.registerPluginInstance(TwrLayoutPlugin())
        bridge?.registerPluginInstance(TwrOfflinePlugin())
        bridge?.registerPluginInstance(voice)
        // Voice belongs to the page that started it: a new page (a reload) or WebKit's
        // process ending leaves nobody to own it, so it ends (docs/mobile.md).
        if let webView = bridge?.webView {
            let watch = TwrPageWatch(inner: webView.navigationDelegate) { [weak voice] in voice?.pageReset() }
            webView.navigationDelegate = watch
            pageWatch = watch
        }
    }
}

/// Stands in front of Capacitor's navigation delegate, passing everything on, to hear when the
/// page goes: a main-frame navigation starts (a reload; the first load too, when nothing runs)
/// or the web content process ends.
private final class TwrPageWatch: NSObject, WKNavigationDelegate {
    private weak var inner: WKNavigationDelegate?
    private let gone: () -> Void

    init(inner: WKNavigationDelegate?, gone: @escaping () -> Void) {
        self.inner = inner
        self.gone = gone
    }

    override func responds(to selector: Selector!) -> Bool {
        super.responds(to: selector) || (inner?.responds(to: selector) ?? false)
    }

    override func forwardingTarget(for selector: Selector!) -> Any? {
        inner?.responds(to: selector) == true ? inner : nil
    }

    func webView(_ webView: WKWebView, didStartProvisionalNavigation navigation: WKNavigation!) {
        gone()
        inner?.webView?(webView, didStartProvisionalNavigation: navigation)
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        gone()
        inner?.webViewWebContentProcessDidTerminate?(webView)
    }
}

// Read reserved regions during updateConstraints: UIKit tracks those reads and
// invalidates this view when the fold or camera changes, even without a resize.
// Build with the iOS 27.1 SDK; deployment requires iOS 17.4 and later, matching the web UI target.
private final class RegionObserver: UIView {
    override class var requiresConstraintBasedLayout: Bool { true }
    private var previousBounds = CGRect.null
    var changed: (([String: Any]) -> Void)?
    override func updateConstraints() {
        super.updateConstraints()
        var result: [String: Any] = ["orientation": "none", "occlusionTop": 0, "occlusions": []]
        if #available(iOS 27.1, *) {
            if let region = reservedRegions(kind: .division).first {
                let frame = region.frame
                result = ["orientation": frame.height > frame.width ? "vertical" : "horizontal",
                          "state": "half-opened", "separating": true,
                          "left": frame.minX, "top": frame.minY,
                          "width": frame.width, "height": frame.height]
            }
            let occlusions = reservedRegions(kind: .occlusion).map(\.frame)
            let top = occlusions.filter { $0.minY <= safeAreaInsets.top + 1 }
                .map(\.maxY).max() ?? 0
            result["occlusionTop"] = top
            result["occlusions"] = occlusions.map { frame in
                ["left": frame.minX, "top": frame.minY,
                 "width": frame.width, "height": frame.height]
            }
        }
        // Include safe-area changes in the event identity even when reserved
        // rectangles stay the same, so the web UI can re-evaluate CSS env insets.
        result["safeAreaInsets"] = ["top": safeAreaInsets.top, "left": safeAreaInsets.left,
                                     "right": safeAreaInsets.right, "bottom": safeAreaInsets.bottom]
        changed?(result)
    }
    override func safeAreaInsetsDidChange() {
        super.safeAreaInsetsDidChange()
        setNeedsUpdateConstraints()
    }
    override func layoutSubviews() {
        super.layoutSubviews()
        if bounds != previousBounds {
            previousBounds = bounds
            setNeedsUpdateConstraints()
        }
    }
}

@objc(TwrLayoutPlugin)
final class TwrLayoutPlugin: CAPPlugin, CAPBridgedPlugin {
    let identifier = "TwrLayoutPlugin"
    let jsName = "TwrLayout"
    let pluginMethods: [CAPPluginMethod] = [
        CAPPluginMethod(name: "current", returnType: CAPPluginReturnPromise),
        CAPPluginMethod(name: "setAppearance", returnType: CAPPluginReturnPromise)
    ]
    private var observer: RegionObserver?
    private var layout: [String: Any] = ["orientation": "none", "occlusionTop": 0, "occlusions": []]
    override func load() {
        DispatchQueue.main.async { [weak self] in
            guard let self, let webView = self.bridge?.webView else { return }
            let observer = RegionObserver(frame: webView.bounds)
            observer.autoresizingMask = [.flexibleWidth, .flexibleHeight]
            observer.isUserInteractionEnabled = false
            observer.backgroundColor = .clear
            observer.changed = { [weak self] next in
                guard let self, !NSDictionary(dictionary: self.layout).isEqual(to: next) else { return }
                self.layout = next
                self.notifyListeners("change", data: next, retainUntilConsumed: true)
            }
            self.observer = observer
            webView.addSubview(observer)
            observer.setNeedsUpdateConstraints()
        }
    }
    @objc func setAppearance(_ call: CAPPluginCall) {
        guard let background = call.getString("background"),
              background.range(of: "^#[0-9a-fA-F]{6}$", options: .regularExpression) != nil,
              let rgb = UInt32(background.dropFirst(), radix: 16) else {
            call.reject("An opaque six-digit hexadecimal background color is required")
            return
        }
        let color = UIColor(red: CGFloat((rgb >> 16) & 255) / 255,
                            green: CGFloat((rgb >> 8) & 255) / 255,
                            blue: CGFloat(rgb & 255) / 255, alpha: 1)
        DispatchQueue.main.async { [weak self] in
            guard let self, let web = self.bridge?.webView else {
                call.reject("The app view is not available")
                return
            }
            self.bridge?.viewController?.view.backgroundColor = color
            web.backgroundColor = color
            web.scrollView.backgroundColor = color
            call.resolve()
        }
    }
    @objc func current(_ call: CAPPluginCall) {
        DispatchQueue.main.async { [weak self] in call.resolve(self?.layout ?? ["orientation": "none", "occlusionTop": 0, "occlusions": []]) }
    }
}
