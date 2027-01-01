import type { ReactNode } from "react";
import { useI18n } from "../i18n";

export function PlusIcon() {
  return (
    <svg
      width="12"
      height="12"
      viewBox="0 0 12 12"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.6"
      strokeLinecap="round"
      aria-hidden="true"
    >
      <line x1="6" y1="2" x2="6" y2="10" />
      <line x1="2" y1="6" x2="10" y2="6" />
    </svg>
  );
}

export default function Column({
  title,
  subtitle,
  onAdd,
  addTitle,
  addNode,
  children,
}: {
  title: string;
  subtitle?: string;
  onAdd?: () => void;
  addTitle?: string;
  /** 自定义右上角添加控件（如带下拉菜单的 PickerMenu）。 */
  addNode?: ReactNode;
  children: ReactNode;
}) {
  const { t } = useI18n();
  return (
    <div className="topology-col">
      <div className="col-header">
        <div className="col-header-info">
          <div className="col-title">{title}</div>
          {subtitle && <div className="col-subtitle">{subtitle}</div>}
        </div>
        {addNode ? (
          addNode
        ) : onAdd ? (
          <button
            type="button"
            className="btn-add-node"
            title={addTitle ?? t("common.add")}
            aria-label={addTitle ?? t("common.add")}
            onClick={(e) => {
              e.stopPropagation();
              onAdd();
            }}
          >
            <PlusIcon />
          </button>
        ) : null}
      </div>
      <div className="topology-col-list">{children}</div>
    </div>
  );
}
