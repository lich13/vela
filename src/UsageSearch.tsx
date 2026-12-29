import { useRef, useState } from "react";
import { Search } from "lucide-react";

/**
 * A search over what is listed. What an input method is still composing is
 * not searched for: the letters on the way to a word would list nothing.
 */
export default function UsageSearch({
  label,
  placeholder = label,
  onSearch,
}: {
  label: string;
  placeholder?: string;
  onSearch: (text: string) => void;
}) {
  const [text, setText] = useState("");
  const composing = useRef(false);
  return (
    <label className="search">
      <Search size={14} aria-hidden="true" />
      <input
        type="search"
        aria-label={label}
        placeholder={placeholder}
        value={text}
        onChange={(e) => {
          setText(e.target.value);
          if (!composing.current) onSearch(e.target.value);
        }}
        onCompositionStart={() => {
          composing.current = true;
        }}
        onCompositionEnd={(e) => {
          composing.current = false;
          onSearch(e.currentTarget.value);
        }}
      />
    </label>
  );
}
