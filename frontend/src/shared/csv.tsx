import { useRef, type ReactNode } from "react";

/** A voter-list CSV: pick a file (its text is loaded into the box) or paste it. */
export function CsvField({
  value,
  onChange,
  fileLabel,
  rows,
  placeholder,
}: {
  value: string;
  onChange: (text: string) => void;
  fileLabel: ReactNode;
  rows: number;
  placeholder: string;
}) {
  const fileInput = useRef<HTMLInputElement>(null);
  return (
    <>
      <label>
        {fileLabel}
        <input
          ref={fileInput}
          type="file"
          accept=".csv,text/csv"
          onChange={async (event) => {
            const file = event.target.files?.[0];
            if (file) onChange(await file.text());
          }}
        />
      </label>
      <label>
        <span className="hint">…or paste it here</span>
        <textarea
          className="mono-input"
          rows={rows}
          value={value}
          onChange={(e) => {
            onChange(e.target.value);
            if (fileInput.current) fileInput.current.value = "";
          }}
          required
          placeholder={placeholder}
        />
      </label>
    </>
  );
}
