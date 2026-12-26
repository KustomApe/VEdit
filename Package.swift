// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "VEdit",
    platforms: [.macOS(.v14)],
    products: [
        .executable(name: "VEdit", targets: ["VEdit"]),
    ],
    dependencies: [
        .package(url: "https://github.com/swiftlang/swift-markdown.git", from: "0.5.0"),
    ],
    targets: [
        .target(
            name: "VEditCore",
            dependencies: [.product(name: "Markdown", package: "swift-markdown")]
        ),
        .executableTarget(
            name: "VEdit",
            dependencies: ["VEditCore"]
        ),
        .testTarget(
            name: "VEditCoreTests",
            dependencies: ["VEditCore"]
        ),
    ]
)
