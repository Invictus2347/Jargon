#if JARGON_SESSION_TESTS
import XCTest
import JargonCore
@testable import Jargon

/// What the mapping and role editors say when a save is refused.
final class EditorErrorTests: XCTestCase {
    func testAMappingCollisionIsExplainedInsteadOfAGenericRetry() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("maps-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: dir) }
        let store = FileMappingStore(directory: dir)
        try store.upsert(Mapping(canonical: "JSON", aliases: [MappingAlias(text: "jay son")]))
        XCTAssertThrowsError(try store.upsert(Mapping(canonical: "Jason", aliases: [MappingAlias(text: "Jay Son")]))) { error in
            XCTAssertEqual(MappingLibrary.message(for: error), "Another mapping already uses one of these trigger phrases.")
        }
        XCTAssertEqual(MappingLibrary.message(for: CocoaError(.fileWriteNoPermission)), "Couldn't save that mapping. Try again.")
    }
}
#endif
