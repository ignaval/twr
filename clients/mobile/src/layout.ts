import { Keyboard } from "@capacitor/keyboard";
import {
  Capacitor,
  registerPlugin,
  type PluginListenerHandle,
} from "@capacitor/core";
import {
  contentFit,
  topOcclusionInset,
  usableViewportHeight,
  type Posture,
} from "./geometry";
export const Layout = registerPlugin<{
  current(): Promise<Posture>;
  setAppearance(options: { background: string }): Promise<void>;
  addListener(
    name: "change",
    callback: (value: Posture) => void,
  ): Promise<PluginListenerHandle>;
}>("TwrLayout");
export async function observeLayout() {
  const root = document.documentElement;
  let lastPosture: Posture = { orientation: "none" };
  const updateViewport = () => apply(lastPosture);
  const apply = (posture: Posture) => {
    lastPosture = posture;
    const viewportHeight = usableViewportHeight(
      posture,
      window.visualViewport?.height ?? window.innerHeight,
    );
    root.style.setProperty("--viewport-height", `${viewportHeight}px`);
    const horizontal = getComputedStyle(document.body);
    const usableLeft = parseFloat(horizontal.paddingLeft) || 0;
    const usableRight =
      document.documentElement.getBoundingClientRect().width -
      (parseFloat(horizontal.paddingRight) || 0);
    root.style.setProperty(
      "--occlusion-top",
      `${topOcclusionInset(posture, usableLeft, usableRight)}px`,
    );
    const style = getComputedStyle(document.body);
    const left = parseFloat(style.paddingLeft) || 0;
    const top = parseFloat(style.paddingTop) || 0;
    const availableHeight =
      viewportHeight - top - (parseFloat(style.paddingBottom) || 0);
    const availableWidth =
      innerWidth - left - (parseFloat(style.paddingRight) || 0);
    const visible =
      posture.orientation === "horizontal"
        ? (posture.top || 0) < availableHeight
        : (posture.left || 0) < availableWidth;
    root.dataset.fold =
      visible && (posture.separating || posture.state === "half-opened")
        ? posture.orientation
        : "none";

    root.style.setProperty(
      "--fold-top",
      `${Math.max(0, (posture.top || 0) - top)}px`,
    );
    root.style.setProperty(
      "--fold-left",
      `${Math.max(0, (posture.left || 0) - left)}px`,
    );
    for (const key of ["left", "top", "width", "height"] as const)
      root.style.setProperty(
        `--hinge-${key}`,
        `${Math.max(0, posture[key] || 0)}px`,
      );
  };
  // Observe the actual content box after safe-area/camera padding. Query containers
  // themselves alter fixed positioning in older supported WebKit (bug 284945).
  const content = document.getElementById("root");
  let contentHeight = 0;
  const setContentHeight = (height: number) => {
    contentHeight = height;
    const fit = contentFit(height, parseFloat(getComputedStyle(root).fontSize));
    root.classList.toggle("short-content", fit.short);
    root.classList.toggle("tiny-content", fit.tiny);
  };
  // A text size change leaves the content box as it was: measure it in lines again.
  const typographyChanged = () => setContentHeight(contentHeight);
  const contentSize = new ResizeObserver((entries) => {
    if (entries[0]) setContentHeight(entries[0].contentRect.height);
  });
  if (content) {
    contentSize.observe(content);
    setContentHeight(content.clientHeight);
  }
  window.addEventListener("twr:typography", typographyChanged);
  updateViewport();
  window.visualViewport?.addEventListener("resize", updateViewport);
  window.addEventListener("resize", updateViewport);
  let listener: PluginListenerHandle | undefined;
  const keyboardListeners: PluginListenerHandle[] = [];
  let viewportFrame = 0;
  let settledViewport: ReturnType<typeof setTimeout> | undefined;
  const settleViewport = () => {
    cancelAnimationFrame(viewportFrame);
    if (settledViewport) clearTimeout(settledViewport);
    // Native safe areas, WebView resizing and CSS env values can settle in
    // different frames. Re-read after layout and once the animation settles.
    updateViewport();
    viewportFrame = requestAnimationFrame(() => {
      viewportFrame = requestAnimationFrame(updateViewport);
    });
    settledViewport = setTimeout(updateViewport, 250);
  };
  const keyboardChanged = (visible: boolean) => {
    root.dataset.keyboard = String(visible);
    settleViewport();
  };
  const postureChanged = (posture: Posture) => {
    lastPosture = posture;
    settleViewport();
  };
  if (["android", "ios"].includes(Capacitor.getPlatform())) {
    postureChanged(await Layout.current());
    listener = await Layout.addListener("change", postureChanged);
    keyboardListeners.push(
      await Keyboard.addListener("keyboardDidShow", () =>
        keyboardChanged(true),
      ),
    );
    keyboardListeners.push(
      await Keyboard.addListener("keyboardDidHide", () =>
        keyboardChanged(false),
      ),
    );
  }
  return () => {
    contentSize.disconnect();
    cancelAnimationFrame(viewportFrame);
    if (settledViewport) clearTimeout(settledViewport);
    delete root.dataset.keyboard;
    for (const handle of keyboardListeners) void handle.remove();
    window.removeEventListener("twr:typography", typographyChanged);
    root.classList.remove("short-content", "tiny-content");
    window.visualViewport?.removeEventListener("resize", updateViewport);
    window.removeEventListener("resize", updateViewport);
    void listener?.remove();
  };
}
