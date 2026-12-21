/* 占位模块已经全部接完真数据了（search / tray / clip 各自有文件），
 * 这个文件留着只是为了让 index.html 的 <script> 列表不用改：
 * 以后再有"先上目录、后补数据"的模块，就在这里 define 一条占位。
 *
 * 注意：defineModule 对重复 id 是**抛错**的（registry.js 里显式检查），
 * 所以这里千万不要再 define 一个已有实现的 id，否则后面所有模块都不会被加载。
 */
