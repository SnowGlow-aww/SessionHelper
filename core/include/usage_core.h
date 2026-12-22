#ifndef USAGE_CORE_H
#define USAGE_CORE_H

/* 用量统计核心库（移植自 cc-switch，MIT）的 C 接口。
 * 所有函数都可在任意线程调用，会阻塞到完成为止。返回的字符串须用 usage_core_free 释放。
 * 返回值统一为 JSON：成功 {"ok": <值>}，失败 {"error": "<说明>"}。 */

/* 打开（必要时创建）数据库。options：{"dbPath": "<绝对路径>"} */
char *usage_core_open(const char *options_json);

/* 执行一条命令。命令名与参数同 cc-switch 的 Tauri 命令，参数为 camelCase 的 JSON 对象。 */
char *usage_core_call(const char *command, const char *args_json);

/* 错误信息的语言："en" 为英文，其余为中文（默认）。只影响之后产生的错误。 */
void usage_core_set_language(const char *language);

void usage_core_free(char *text);

#endif
