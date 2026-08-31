export function summarizeRecycleResults(results = []) {
  const list = Array.isArray(results) ? results : [];
  const succeeded = list.filter(result => result?.ok).length;
  const failed = list.length - succeeded;
  if (!list.length) return null;
  return {
    succeeded,
    failed,
    title: failed ? 'TB 姬回收文件' : 'TB 姬已完成回收',
    body: failed
      ? `已送入回收站 ${succeeded} 个项目，${failed} 个项目处理失败。`
      : `已将 ${succeeded} 个项目送入 Windows 回收站。`,
  };
}
