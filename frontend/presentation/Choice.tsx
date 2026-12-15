import { Select, SelectContent, SelectItem, SelectItemIndicator, SelectTrigger, SelectValue } from "@ui-sdk/react/select";

type Option = { value: string; label: string; disabled?: boolean; title?: string };

export function Choice({ label, value, items, disabled, className, onValueChange }: {
  label: string; value: string; items: Option[]; disabled?: boolean;
  className?: string; onValueChange: (value: string) => void;
}) {
  return <Select items={items} value={value} disabled={disabled} onValueChange={next => onValueChange(next ?? "")}>
    <SelectTrigger aria-label={label} className={className}>
      <SelectValue/>
    </SelectTrigger>
    <SelectContent sideOffset={4}>
      {items.map(item => <SelectItem key={item.value} value={item.value} disabled={item.disabled} title={item.title}>
        {item.label}<SelectItemIndicator/>
      </SelectItem>)}
    </SelectContent>
  </Select>;
}
