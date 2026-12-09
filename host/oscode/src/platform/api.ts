export const apiUrl = (path: string) => path

export function localFetch(input: string, options: RequestInit = {}): Promise<Response> {
  const headers = new Headers(options.headers)
  headers.set('X-OScode-Request', '1')
  return fetch(input, { ...options, headers })
}

export async function request<T>(path: string, options?: RequestInit): Promise<T> {
  const response = await localFetch(path, options)
  const result = await response.json()
  if (!response.ok) throw new Error(result.detail?.message || '请求失败（HTTP ' + response.status + '）')
  return result as T
}
