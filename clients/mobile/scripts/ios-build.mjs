import { existsSync, readFileSync } from "node:fs";
import { execFileSync } from "node:child_process";
try {
  const push = process.argv.includes("--push");
  const sdk = push ? "iphoneos" : "iphonesimulator";
  const local = "mobile/ios/push.local.xcconfig";
  if (push && !existsSync(local))
    throw new Error(
      "Copy push.local.example.xcconfig to push.local.xcconfig and set your push-capable Apple team first.",
    );
  // `-xcconfig` applies to every target: an entitlements file set there would sign the
  // TwrWidgets extension with the app's push entitlements too.
  if (
    existsSync(local) &&
    /^\s*CODE_SIGN_ENTITLEMENTS\b/m.test(readFileSync(local, "utf8"))
  )
    throw new Error(
      "push.local.xcconfig sets CODE_SIGN_ENTITLEMENTS: rename it to TWR_PUSH_ENTITLEMENTS (see push.local.example.xcconfig), which the App target alone uses.",
    );
  const version = execFileSync("xcrun", ["--sdk", sdk, "--show-sdk-version"], {
    encoding: "utf8",
  })
    .trim()
    .split(".")
    .map(Number);
  if (version[0] < 27 || (version[0] === 27 && (version[1] || 0) < 1))
    throw new Error(
      "iOS Simulator SDK 27.1 or newer is required for native folding-display support.",
    );
  execFileSync(
    "xcodebuild",
    [
      "-project",
      "mobile/ios/App/App.xcodeproj",
      "-scheme",
      "App",
      "-configuration",
      "Debug",
      "-sdk",
      sdk,
      "-derivedDataPath",
      "mobile/ios/App/DerivedData",
      ...(push
        ? [
            "-xcconfig",
            "mobile/ios/push.local.xcconfig",
            "-destination",
            "generic/platform=iOS",
          ]
        : ["CODE_SIGNING_ALLOWED=YES", "CODE_SIGN_IDENTITY=-"]),
      "build",
    ],
    { stdio: "inherit" },
  );
} catch (error) {
  console.error(
    "Install and open Xcode 27.1 or newer, then install an iOS Simulator runtime.",
  );
  console.error(error.message);
  process.exitCode = 1;
}
