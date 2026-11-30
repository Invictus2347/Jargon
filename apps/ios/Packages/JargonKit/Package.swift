// swift-tools-version: 6.2
import PackageDescription

let package = Package(
    name: "JargonKit",
    platforms: [.iOS(.v26), .macOS(.v26)],
    products: [
        .library(name: "JargonCore", targets: ["JargonCore"]),
        .library(name: "JargonSpeech", targets: ["JargonSpeech"]),
        .library(name: "JargonRewrite", targets: ["JargonRewrite"]),
        // A product only so the app's unit tests, which are generated from project.yml, can link it. No shipped
        // target depends on it.
        .library(name: "JargonTestSupport", targets: ["JargonTestSupport"])
    ],
    targets: [
        .target(name: "JargonCore"),
        .target(name: "JargonSpeech", dependencies: ["JargonCore"]),
        .target(name: "JargonRewrite", dependencies: ["JargonCore"]),
        // Test helpers (manual clock, waiting on a condition), shared with the app's unit tests.
        .target(name: "JargonTestSupport", path: "Tests/JargonTestSupport"),
        .testTarget(name: "JargonCoreTests", dependencies: ["JargonCore"], resources: [.copy("Fixtures")]),
        .testTarget(name: "JargonSpeechTests", dependencies: ["JargonSpeech", "JargonTestSupport"]),
        .testTarget(name: "JargonRewriteTests", dependencies: ["JargonRewrite", "JargonTestSupport"])
    ]
)
