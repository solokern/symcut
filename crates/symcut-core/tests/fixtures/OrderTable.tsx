import { memo, useCallback, useMemo, useState } from "react";

type SortKey = "placedAt" | "total";

export interface Order {
  id: string;
  customer: string;
  placedAt: string;
  total: number;
}

interface OrderTableProps {
  orders: Order[];
  onOpen(id: string): void;
}

const currency = new Intl.NumberFormat("en", { style: "currency", currency: "EUR" });

export function useSortedOrders(orders: Order[], initial: SortKey = "placedAt") {
  const [key, setKey] = useState<SortKey>(initial);
  const [descending, setDescending] = useState(true);

  const sorted = useMemo(() => {
    const direction = descending ? -1 : 1;
    return [...orders].sort((a, b) => (a[key] > b[key] ? direction : -direction));
  }, [orders, key, descending]);

  const toggle = useCallback(
    (next: SortKey) => {
      if (next === key) {
        setDescending((value) => !value);
      } else {
        setKey(next);
        setDescending(true);
      }
    },
    [key],
  );

  return { sorted, key, descending, toggle };
}

const OrderRow = memo(function OrderRow({ order, onOpen }: { order: Order; onOpen(id: string): void }) {
  const handleClick = () => onOpen(order.id);
  return (
    <tr onClick={handleClick}>
      <td>{order.customer}</td>
      <td>{new Date(order.placedAt).toLocaleDateString()}</td>
      <td className="numeric">{currency.format(order.total)}</td>
    </tr>
  );
});

export const EmptyState = ({ message }: { message: string }) => (
  <p role="status">
    {message} {"function Fake() {}"}
  </p>
);

export default function OrderTable({ orders, onOpen }: OrderTableProps) {
  const { sorted, key, descending, toggle } = useSortedOrders(orders);
  const arrow = descending ? "↓" : "↑";

  if (sorted.length === 0) {
    return <EmptyState message="No orders yet" />;
  }

  return (
    <table>
      <thead>
        <tr>
          <th>Customer</th>
          <th>
            <button onClick={() => toggle("placedAt")}>Placed {key === "placedAt" && arrow}</button>
          </th>
          <th>
            <button onClick={() => toggle("total")}>Total {key === "total" && arrow}</button>
          </th>
        </tr>
      </thead>
      <tbody>
        {sorted.map((order) => (
          <OrderRow key={order.id} order={order} onOpen={onOpen} />
        ))}
      </tbody>
    </table>
  );
}
