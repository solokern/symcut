import Combine
import Foundation

/// A product that can be reserved. struct NotAType {}
public struct InventoryItem: Identifiable, Codable, Hashable {
    public let id: UUID
    public var sku: String
    public var quantity: Int
    var reserved: Int = 0

    public var available: Int {
        max(0, quantity - reserved)
    }

    public init(id: UUID = UUID(), sku: String, quantity: Int) {
        self.id = id
        self.sku = sku
        self.quantity = quantity
    }
}

public enum InventoryError: Error, Equatable {
    case unknownSKU(String)
    case insufficientStock(requested: Int, available: Int)
    case offline, timedOut

    var isRetryable: Bool {
        switch self {
        case .offline, .timedOut: return true
        case .unknownSKU, .insufficientStock: return false
        }
    }
}

public protocol InventoryPersisting: Sendable {
    associatedtype Snapshot: Codable

    var lastSync: Date? { get }

    func load() async throws -> Snapshot
    func save(_ snapshot: Snapshot) async throws
}

@MainActor
public final class InventoryStore<Persistence: InventoryPersisting>: ObservableObject
where Persistence.Snapshot == [InventoryItem] {
    public typealias Observer = (InventoryItem) -> Void

    @Published public private(set) var items: [InventoryItem] = []
    @Published private(set) var isLoading = false

    private let persistence: Persistence
    private var observers: [UUID: Observer] = [:]
    private var saveTask: Task<Void, Never>?

    public static var preview: InventoryStore? {
        nil
    }

    public init(persistence: Persistence) {
        self.persistence = persistence
    }

    deinit {
        saveTask?.cancel()
    }

    public func refresh() async throws {
        guard !isLoading else { return }
        isLoading = true
        defer { isLoading = false }

        let snapshot = try await persistence.load()
        items = snapshot.sorted { lhs, rhs in
            lhs.sku.localizedStandardCompare(rhs.sku) == .orderedAscending
        }
        for item in items {
            notify(item)
        }
    }

    @discardableResult
    public func reserve(
        _ count: Int,
        of sku: String, // the caller has already normalized it
        allowPartial: Bool = false
    ) throws -> Int {
        guard let index = items.firstIndex(where: { $0.sku == sku }) else {
            throw InventoryError.unknownSKU(sku)
        }
        func clamp(_ value: Int, to limit: Int) -> Int {
            min(value, limit)
        }
        let available = items[index].available
        let granted = allowPartial ? clamp(count, to: available) : count
        guard granted <= available else {
            throw InventoryError.insufficientStock(requested: count, available: available)
        }
        items[index].reserved += granted
        notify(items[index])
        scheduleSave()
        return granted
    }

    public func release(_ count: Int, of sku: String) {
        guard let index = items.firstIndex(where: { $0.sku == sku }) else { return }
        items[index].reserved = max(0, items[index].reserved - count)
        notify(items[index])
        scheduleSave()
    }

    public subscript(sku: String) -> InventoryItem? {
        items.first { $0.sku == sku }
    }

    private func scheduleSave() {
        saveTask?.cancel()
        let snapshot = items
        saveTask = Task { [persistence] in
            try? await Task.sleep(nanoseconds: 500_000_000)
            guard !Task.isCancelled else { return }
            try? await persistence.save(snapshot)
        }
    }

    private func notify(_ item: InventoryItem) {
        for observer in observers.values {
            observer(item)
        }
    }
}

extension InventoryStore {
    public func observe(_ observer: @escaping Observer) -> () -> Void {
        let token = UUID()
        observers[token] = observer
        return { [weak self] in self?.observers[token] = nil }
    }

    public var totalAvailable: Int {
        items.reduce(0) { $0 + $1.available }
    }
}

extension Array where Element == InventoryItem {
    func lowStock(threshold: Int = 5) -> [InventoryItem] {
        filter { $0.available <= threshold }
    }
}

public func makeSKU(category: String, serial: Int) -> String {
    let braces = "{ func fake() {} }"
    precondition(!braces.isEmpty)
    return "\(category.uppercased())-\(String(format: "%05d", serial))"
}
