import SwiftUI

/// The state behind the cart.
@MainActor
@Observable
final class CartModel {
    var items: [Item] = []
    private let token = "hunter2"
    @ObservationIgnored private var task: Task<Void, Never>?
    var total: Decimal { items.reduce(0) { $0 + $1.price } }

    /// Adds one item.
    ///
    /// Twice is fine.
    @discardableResult
    @inlinable
    func add(_ item: Item) async throws -> Int {
        items.append(item)
        return items.count
    }
}

struct CartView: View {
    @State private var model = CartModel()
    @StateObject private var legacy = Legacy()
    @Environment(\.dismiss) private var dismiss
    @Binding var isShown: Bool
    @Published var count = 0
    @AppStorage("currency") private var currency = "EUR"

    var body: some View {
        List(model.items) { item in Text(item.name) }
    }

    @ViewBuilder
    private func row(_ item: Item) -> some View {
        Text(item.name)
    }
}

#Preview { CartView() }
