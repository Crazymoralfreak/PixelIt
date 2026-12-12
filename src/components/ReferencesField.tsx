// Pictures that show a generator what the result should look like.

import { api } from "../api";
import { thumbUrl } from "../api/urls";
import { useApp } from "../app/context";
import { useT } from "../i18n";
import { fileName } from "../lib/format";
import { MAX_REFERENCES } from "../lib/templates";
import { Button, Field } from "../ui";

export function ReferencesField({
  value,
  onChange,
  taken,
}: {
  value: readonly string[];
  onChange: (files: string[]) => void;
  /** Whether the chosen generator looks at references. */
  taken: boolean;
}) {
  const { t } = useT();
  const { showError } = useApp();

  const add = () => {
    api
      .pickFiles(true)
      .then((chosen) => {
        const fresh = chosen.filter((file) => !value.includes(file));
        if (fresh.length > 0) {
          onChange([...value, ...fresh].slice(0, MAX_REFERENCES));
        }
      })
      .catch(showError);
  };

  return (
    <>
      <Field label={t("studio.references")} hint={value.length === 0 ? t("studio.referencesHint", { count: MAX_REFERENCES }) : undefined}>
        <div className="references">
          {value.map((file) => (
            <span key={file} className="reference" title={file}>
              <img className="reference-image" src={thumbUrl({ path: file, modified: 0 }, 96)} alt="" draggable={false} />
              <span className="reference-name">{fileName(file)}</span>
              <button
                type="button"
                className="reference-remove"
                aria-label={t("studio.referenceRemove")}
                title={t("studio.referenceRemove")}
                onClick={() => onChange(value.filter((item) => item !== file))}
              >
                ×
              </button>
            </span>
          ))}
          <Button small disabled={value.length >= MAX_REFERENCES} onClick={add}>
            {t("studio.referenceAdd")}
          </Button>
        </div>
      </Field>
      {value.length > 0 && !taken ? <p className="tool-text">{t("studio.referencesSkipped")}</p> : null}
    </>
  );
}
