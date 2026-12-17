/**
 * 把 core 返回的只读状态排成展示行。只做字段到文案的映射，不做业务判断。
 * @param {{ product_name: string, registered_slots: number, judgeable_slots: number, evidence_grades: string[] } | null} status
 * @returns {{ label: string, value: string }[]}
 */
export function statusRows(status) {
  if (!status) {
    return [];
  }
  return [
    { label: '已登记槽位', value: String(status.registered_slots) },
    { label: '可判定槽位', value: String(status.judgeable_slots) },
    { label: '证据等级', value: status.evidence_grades.join(' · ') },
  ];
}