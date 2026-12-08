/**
 * 只读：这是 P4 的视觉与交互规格，**不是实现**。
 * 视觉结论已进 `src/`（components/ui、features/*）；这里的 mock 数据、假进度、calcPrice 一律不得搬回代码。
 */
import React, { useState, useEffect, useRef, useMemo, useCallback } from 'react';
import {
  Play, Pause, Plus, Trash2, Copy, ArrowUpToLine, Settings, HelpCircle,
  Search, FolderOpen, Image as ImageIcon, Bookmark, Check, X, AlertTriangle,
  RefreshCw, Download, RotateCcw, Eye, EyeOff, ChevronDown, ChevronRight,
  MoreHorizontal, Upload, FileText, Sparkles, Wifi, WifiOff, Info,
  Layers, Film, Clock, ShieldAlert, CheckCircle2, XCircle, HelpCircle as QuestionIcon,
  Sliders, Volume2, VolumeX, ExternalLink, Edit3, Archive, HardDrive
} from 'lucide-react';

// ============================================================================
// 1. DOMAIN MODELS & CONSTANTS (Faithful to TECH.md & PRD.md)
// ============================================================================

const MODELS = [
  {
    code: 'GEMINI_OMNI_FLASH_1_1',
    apiCode: 'LF_OM_1_1_FLASH',
    name: 'Omni Flash 1.2',
    resolutions: ['720P', '1080P', '4K'],
    ratios: ['16:9', '9:16'],
    durations: [5, 10, 15],
    maxImages: 10,
    hasVoice: false,
    pricing: {
      '720P': { 5: 165, 10: 330, 15: 495 },
      '1080P': { 5: 240, 10: 480, 15: 720 },
      '4K': { 5: 420, 10: 840, 15: 1260 },
    },
  },
  {
    code: 'SEED_MINI',
    apiCode: 'doubao-seedance-2-0-mini',
    name: 'Seedance 2.0 mini',
    resolutions: ['480P', '720P', '1080P'],
    ratios: ['9:16', '16:9', '1:1', '4:3', '3:4', '21:9'],
    durations: [5, 10, 15],
    maxImages: 9,
    hasVoice: true,
    pricing: {
      '480P': { 5: 35, 10: 70, 15: 105 },
      '720P': { 5: 65, 10: 130, 15: 195 },
      '1080P': { 5: 110, 10: 220, 15: 330 },
    },
  },
  {
    code: 'SEED_V25',
    apiCode: 'doubao-seedance-2-5',
    name: 'Seedance 2.5',
    resolutions: ['480P', '720P', '1080P'],
    ratios: ['9:16', '16:9', '1:1', '4:3', '3:4', '21:9'],
    durations: [5, 10, 15, 20, 25, 30],
    maxImages: 30,
    hasVoice: true,
    pricing: {
      '480P': { 5: 50, 10: 100, 15: 150, 20: 200, 25: 250, 30: 300 },
      '720P': { 5: 90, 10: 180, 15: 270, 20: 360, 25: 450, 30: 540 },
      '1080P': { 5: 160, 10: 320, 15: 480, 20: 640, 25: 800, 30: 960 },
    },
  },
  {
    code: 'SEED',
    apiCode: 'doubao-seedance-2-0',
    name: 'Seedance 2.0',
    resolutions: ['480P', '720P', '1080P'],
    ratios: ['9:16', '16:9', '1:1', '4:3', '3:4', '21:9'],
    durations: [5, 10, 15],
    maxImages: 9,
    hasVoice: true,
    pricing: {
      '480P': { 5: 45, 10: 90, 15: 135 },
      '720P': { 5: 80, 10: 160, 15: 240 },
      '1080P': { 5: 140, 10: 280, 15: 420 },
    },
  },
];

// Status metadata table matching TECH.md §2.4
const STATUS_TABLE = {
  draft:           { label: '待发',     holdsSlot: false, terminal: false, tone: 'neutral' },
  pending:         { label: '排队中',   holdsSlot: false, terminal: false, tone: 'slate' },
  submitting:      { label: '提交中',   holdsSlot: true,  terminal: false, tone: 'blue' },
  running:         { label: '生成中',   holdsSlot: true,  terminal: false, tone: 'blue' },
  timeout:         { label: '超时',     holdsSlot: true,  terminal: false, tone: 'amber' },
  unresolved:      { label: '未解决',   holdsSlot: false, terminal: false, tone: 'amber' },
  download_failed: { label: '下载失败', holdsSlot: false, terminal: false, tone: 'red' },
  done:            { label: '已完成',   holdsSlot: false, terminal: true,  tone: 'green' },
  no_artifact:     { label: '无产物',   holdsSlot: false, terminal: true,  tone: 'red' },
  failed:          { label: '失败',     holdsSlot: false, terminal: true,  tone: 'red' },
  expired:         { label: '已失效',   holdsSlot: false, terminal: true,  tone: 'gray' },
};

// Curated SVG product photography placeholders (Self-contained, crisp Apple product style)
const makeSvgCover = (bg1, bg2, accent, title, shape = 'bottle') => {
  const shapes = {
    bottle: `<rect x="44" y="24" width="32" height="12" rx="4" fill="${accent}" opacity="0.9"/><rect x="36" y="36" width="48" height="62" rx="14" fill="white" fill-opacity="0.92"/><rect x="44" y="52" width="32" height="20" rx="4" fill="${accent}" fill-opacity="0.25"/>`,
    watch: `<rect x="48" y="16" width="24" height="88" rx="6" fill="#1d1d1f" opacity="0.75"/><rect x="34" y="34" width="52" height="52" rx="16" fill="white" stroke="${accent}" stroke-width="3"/><circle cx="60" cy="60" r="14" fill="${accent}" fill-opacity="0.3"/>`,
    headphones: `<path d="M32 64 C32 36, 88 36, 88 64" stroke="white" stroke-width="7" fill="none" stroke-linecap="round"/><rect x="25" y="56" width="14" height="28" rx="7" fill="white"/><rect x="81" y="56" width="14" height="28" rx="7" fill="white"/><circle cx="60" cy="70" r="10" fill="${accent}" fill-opacity="0.5"/>`,
    camera: `<rect x="26" y="38" width="68" height="46" rx="12" fill="white" fill-opacity="0.95"/><circle cx="60" cy="61" r="16" fill="${bg1}" stroke="${accent}" stroke-width="4"/><circle cx="60" cy="61" r="6" fill="white" fill-opacity="0.8"/>`,
    sneaker: `<path d="M24 74 Q45 50 72 56 L96 68 Q98 80 86 82 L26 82 Z" fill="white" fill-opacity="0.95"/><path d="M36 70 L66 70" stroke="${accent}" stroke-width="4" stroke-linecap="round"/>`,
    perfume: `<rect x="50" y="22" width="20" height="14" rx="3" fill="${accent}"/><polygon points="36,38 84,38 90,94 30,94" fill="white" fill-opacity="0.9"/><circle cx="60" cy="66" r="12" fill="${accent}" fill-opacity="0.35"/>`,
  };
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 120 120">
    <defs>
      <linearGradient id="g" x1="0" y1="0" x2="1" y2="1">
        <stop offset="0%" stop-color="${bg1}"/>
        <stop offset="100%" stop-color="${bg2}"/>
      </linearGradient>
    </defs>
    <rect width="120" height="120" fill="url(#g)"/>
    <circle cx="95" cy="25" r="35" fill="white" fill-opacity="0.14"/>
    ${shapes[shape] || shapes.bottle}
    <text x="60" y="111" font-family="-apple-system, sans-serif" font-size="9" font-weight="600" fill="white" fill-opacity="0.85" text-anchor="middle">${title}</text>
  </svg>`;
  return `data:image/svg+xml;utf8,${encodeURIComponent(svg)}`;
};

const SAMPLE_ASSETS = [
  { id: 'lib_01', name: '精华液主图.jpg', sizeBytes: 1843200, url: makeSvgCover('#3B82F6', '#1D4ED8', '#93C5FD', 'SERUM PRO', 'bottle') },
  { id: 'lib_02', name: '智能手表特写.png', sizeBytes: 2457600, url: makeSvgCover('#6366F1', '#4338CA', '#A5B4FC', 'WATCH ULTRA', 'watch') },
  { id: 'lib_03', name: '降噪耳机纯白背景.jpg', sizeBytes: 1520000, url: makeSvgCover('#0EA5E9', '#0369A1', '#BAE6FD', 'STUDIO PODS', 'headphones') },
  { id: 'lib_04', name: '复古微单相机.webp', sizeBytes: 3120000, url: makeSvgCover('#F59E0B', '#B45309', '#FDE68A', 'LEICA M11', 'camera') },
  { id: 'lib_05', name: '跑鞋侧拍图.jpg', sizeBytes: 2105000, url: makeSvgCover('#10B981', '#047857', '#A7F3D0', 'AERO RUN', 'sneaker') },
  { id: 'lib_06', name: '木质香氛玻璃瓶.png', sizeBytes: 2890000, url: makeSvgCover('#EC4899', '#9D174D', '#FBCFE8', 'OUD WOOD', 'perfume') },
];

const INITIAL_PRESETS = [
  {
    id: 'pre_1',
    name: '电商主图慢推',
    text: '商品主体是 [img=1]，镜头缓慢推进，柔和棚拍自然光，细节质感拉满，高级极简背景',
    assets: [SAMPLE_ASSETS[0]],
  },
  {
    id: 'pre_2',
    name: '双图场景融合',
    text: '将 [img=1] 放置在 [img=2] 展示的现代极简展台上，光影自然衔接，电影级景深，4K 商业广告质感',
    assets: [SAMPLE_ASSETS[1], SAMPLE_ASSETS[2]],
  },
  {
    id: 'pre_3',
    name: '360° 环绕展示',
    text: '围绕 [img=1] 进行平稳 360 度环绕拍摄，金属与玻璃表面呈现细腻高光流动，节奏舒缓',
    assets: [SAMPLE_ASSETS[3]],
  },
  {
    id: 'pre_4',
    name: null, // Tests unnamed preset fallback (first 16 chars)
    text: '镜头缓慢推进，人物转头看镜头，自然光洒在产品轮廓上，温暖氛围感',
    assets: [SAMPLE_ASSETS[5]],
  },
];

const randomHex8 = () => Math.floor(Math.random() * 0xffffffff).toString(16).padStart(8, '0');

const calcPrice = (modelCode, resolution, duration) => {
  const m = MODELS.find((item) => item.code === modelCode);
  if (!m) return null;
  return m.pricing?.[resolution]?.[duration] ?? null;
};

const formatDurationTimer = (sec) => {
  const m = Math.floor(sec / 60).toString().padStart(2, '0');
  const s = Math.floor(sec % 60).toString().padStart(2, '0');
  return `${m}:${s}`;
};

const formatBytes = (bytes) => {
  if (!bytes) return '0 B';
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(0)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
};

const slugify = (text, maxLen = 16) => {
  const cleaned = text.replace(/[\r\n\t]+/g, ' ').replace(/[\\/:*?"<>|]/g, '').trim().replace(/\s+/g, '_');
  return (cleaned || 'prompt').slice(0, maxLen);
};

// Initial realistic Task Center records covering all statuses
const INITIAL_TASKS = [
  {
    id: 'a3f9c1e2',
    batchId: 'b7d21f04',
    status: 'running',
    prompt: '商品主体是 [img=1]，镜头缓慢推进，柔和棚拍光影，玻璃瓶身折射高级光泽',
    model: 'GEMINI_OMNI_FLASH_1_1',
    resolution: '720P',
    ratio: '9:16',
    duration: 5,
    voice: false,
    images: [SAMPLE_ASSETS[0]],
    files: [],
    filesMissing: false,
    lost: false,
    unitCost: 165,
    spent: 165,
    elapsedSec: 134, // 02:14
    error: null,
    attemptCount: 0,
    createdAt: Date.now() - 140000,
  },
  {
    id: '7b2e4d91',
    batchId: 'b7d21f04',
    status: 'running',
    prompt: '智能手表在旋转展台上缓缓转动，屏幕亮起微光，暗调科技感商业大片',
    model: 'SEED_V25',
    resolution: '1080P',
    ratio: '16:9',
    duration: 10,
    voice: true,
    images: [SAMPLE_ASSETS[1]],
    files: [],
    filesMissing: false,
    lost: false,
    unitCost: 320,
    spent: 320,
    elapsedSec: 58, // 00:58
    error: null,
    attemptCount: 0,
    createdAt: Date.now() - 62000,
  },
  {
    id: 'c1d4f8a3',
    batchId: 'b7d21f04',
    status: 'timeout',
    prompt: '降噪耳机悬浮在半空中，声波涟漪向四周扩散，极简纯白空间',
    model: 'SEED',
    resolution: '1080P',
    ratio: '9:16',
    duration: 15,
    voice: false,
    images: [SAMPLE_ASSETS[2]],
    files: [],
    filesMissing: false,
    lost: false,
    unitCost: 420,
    spent: 420,
    elapsedSec: 1245, // 20:45
    error: { message: '生成较慢，仍在跟进（已超时 1/3 次）', detail: '{"code":200,"data":{"id":"2127604932748652991","status":2,"progress":"processing"}}' },
    attemptCount: 0,
    createdAt: Date.now() - 1250000,
  },
  {
    id: '9e4a2b10',
    batchId: 'a1029f33',
    status: 'done',
    prompt: '开箱视频，镜头从俯拍缓缓推近复古微单相机，镜头盖自动打开，自然晨光',
    model: 'GEMINI_OMNI_FLASH_1_1',
    resolution: '1080P',
    ratio: '16:9',
    duration: 5,
    voice: false,
    images: [SAMPLE_ASSETS[3]],
    files: [{ path: '2026-12-02/开箱视频_镜头从俯拍缓缓_9e4a2b10.mp4', name: '开箱视频_镜头从俯拍缓缓_9e4a2b10.mp4', bytes: 6425074, present: true }],
    filesMissing: false,
    lost: false,
    unitCost: 240,
    spent: 240,
    elapsedSec: 271, // 04:31
    error: null,
    attemptCount: 0,
    createdAt: Date.now() - 3600000,
  },
  {
    id: '4f8d1c29',
    batchId: 'a1029f33',
    status: 'failed',
    prompt: '跑鞋在雨夜霓虹街道上飞驰踩过水洼，水花慢动作飞溅',
    model: 'SEED_MINI',
    resolution: '720P',
    ratio: '9:16',
    duration: 5,
    voice: false,
    images: [SAMPLE_ASSETS[4]],
    files: [],
    filesMissing: false,
    lost: false,
    unitCost: 65,
    spent: 65,
    elapsedSec: 42,
    error: {
      message: '上游 500 · 服务端内部错误（已重试 3 次）',
      detail: '{\n  "code": 500,\n  "errorCode": "UPSTREAM_RENDER_TIMEOUT",\n  "errorMsg": "Internal Server Error: worker node gpu-042 connection reset",\n  "requestId": "req_98a76b54c321"\n}',
    },
    attemptCount: 3,
    createdAt: Date.now() - 5400000,
  },
  {
    id: '2d6b8e77',
    batchId: 'a1029f33',
    status: 'download_failed',
    prompt: '木质香氛玻璃瓶置于苔藓与溪流石上，晨雾缭绕，微风吹动叶片',
    model: 'SEED_V25',
    resolution: '720P',
    ratio: '9:16',
    duration: 5,
    voice: true,
    images: [SAMPLE_ASSETS[5]],
    files: [],
    filesMissing: true,
    lost: false,
    unitCost: 90,
    spent: 90,
    elapsedSec: 215,
    error: {
      message: 'CDN 下载连接中断（已重试 3 次）',
      detail: '{\n  "code": 200,\n  "data": {\n    "id": "2127604932748651102",\n    "status": 3,\n    "resultList": [{ "status": 1, "url": "https://cdn.linkfox.com/v/2d6b8e77.mp4" }]\n  }\n}',
    },
    attemptCount: 0,
    createdAt: Date.now() - 7200000,
  },
  {
    id: '8c1a5f03',
    batchId: '98bc1100',
    status: 'no_artifact',
    prompt: '商品展示，镜头缓慢推进，背景纯白，光影柔和',
    model: 'SEED_MINI',
    resolution: '480P',
    ratio: '9:16',
    duration: 5,
    voice: false,
    images: [SAMPLE_ASSETS[0]],
    files: [],
    filesMissing: false,
    lost: false,
    unitCost: 35,
    spent: 35,
    elapsedSec: 189,
    error: {
      message: '上游说成功，但没返回视频（可能未通过内容安全复检）',
      detail: '{\n  "code": 200,\n  "data": {\n    "id": "2127604932748650088",\n    "status": 3,\n    "errorMsg": "",\n    "resultList": []\n  }\n}',
    },
    attemptCount: 0,
    createdAt: Date.now() - 9800000,
  },
  {
    id: '5e9f0a12',
    batchId: '98bc1100',
    status: 'done',
    prompt: '极简北欧风桌面搭配 [img=1]，阳光透过百叶窗形成斑驳光影',
    model: 'SEED_MINI',
    resolution: '720P',
    ratio: '16:9',
    duration: 5,
    voice: false,
    images: [SAMPLE_ASSETS[3]],
    files: [{ path: '2026-12-01/极简北欧风桌面搭配_5e9f0a12.mp4', name: '极简北欧风桌面搭配_5e9f0a12.mp4', bytes: 4120390, present: false }], // Simulates missing local file!
    filesMissing: true,
    lost: false,
    unitCost: 65,
    spent: 65,
    elapsedSec: 198,
    error: null,
    attemptCount: 0,
    createdAt: Date.now() - 86400000,
  },
];

const INITIAL_DRAFTS = [
  {
    id: 'd104a8c1',
    prompt: '商品主体是 [img=1]，背景换成 [img=2] 的高级工作室氛围，镜头环绕推进',
    model: 'GEMINI_OMNI_FLASH_1_1',
    resolution: '720P',
    ratio: '9:16',
    duration: 5,
    voice: false,
    images: [SAMPLE_ASSETS[0], SAMPLE_ASSETS[2]],
  },
  {
    id: 'd209b3e4',
    prompt: '特写镜头展示 [img=1] 表盘细节，光线随时间流逝缓缓扫过金属表壳',
    model: 'SEED_V25',
    resolution: '1080P',
    ratio: '16:9',
    duration: 10,
    voice: true,
    images: [SAMPLE_ASSETS[1]],
  },
  {
    id: 'd315c7f9',
    prompt: '跑鞋在极简水泥展台上 360 度旋转，底部微弱反射光影',
    model: 'SEED_MINI',
    resolution: '720P',
    ratio: '9:16',
    duration: 5,
    voice: false,
    images: [SAMPLE_ASSETS[4]],
  },
];

// ============================================================================
// 2. MAIN APPLICATION COMPONENT
// ============================================================================

export default function App() {
  // --- Demo Scenario State (Normal / NoKey / CatalogFailed / Offline / AbnormalExit) ---
  const [scenario, setScenario] = useState('normal'); // 'normal' | 'no_key' | 'catalog_failed' | 'offline'
  const [showCrashBanner, setShowCrashBanner] = useState(false);

  // --- Layout Split Sizes (Draggable!) ---
  const [leftWidth, setLeftWidth] = useState(390);
  const [editorSplitRatio, setEditorSplitRatio] = useState(0.55);
  const workspaceRef = useRef(null);
  const isDraggingH = useRef(false);
  const isDraggingV = useRef(false);

  // --- Global Config ---
  const [config, setConfig] = useState({
    apiKey: 'sk-a862f91e4c0b8821d3e9',
    defaultModel: 'GEMINI_OMNI_FLASH_1_1',
    defaultResolution: '720P',
    defaultRatio: '9:16',
    defaultDuration: 5,
    outputDir: 'output/',
    dateSubdir: true,
    nameFormat: 'summary_id', // 'summary_id' | 'id_only' | 'custom'
    nameTemplate: '{date}_{prompt}_{id}',
    concurrency: 2,
    maxAttempts: 3,
    clearEditorAfterQueue: true,
    confirmBeforePublish: true,
    confirmPresetOverwrite: true,
    notifyOnFinish: true,
    soundOnFinish: 'off', // 'off' | 'system' | 'custom'
  });

  // --- Core Data Stores ---
  const [tasks, setTasks] = useState(INITIAL_TASKS);
  const [drafts, setDrafts] = useState(INITIAL_DRAFTS);
  const [library, setLibrary] = useState(SAMPLE_ASSETS);
  const [presets, setPresets] = useState(INITIAL_PRESETS);

  // --- Composer (Editor) State ---
  const [editingDraftId, setEditingDraftId] = useState(null);
  const [editorImages, setEditorImages] = useState([SAMPLE_ASSETS[5]]);
  const [editorPrompt, setEditorPrompt] = useState('镜头缓慢推进，展示 [img=1] 的玻璃瓶身光泽，自然晨光');
  const [editorModel, setEditorModel] = useState('GEMINI_OMNI_FLASH_1_1');
  const [editorResolution, setEditorResolution] = useState('720P');
  const [editorRatio, setEditorRatio] = useState('9:16');
  const [editorDuration, setEditorDuration] = useState(5);
  const [editorVoice, setEditorVoice] = useState(false);
  const [modelAdaptNotice, setModelAdaptNotice] = useState(null);
  const [validationErrors, setValidationErrors] = useState([]);
  const [draggedImgIdx, setDraggedImgIdx] = useState(null);

  // --- Task Center Filter & Search ---
  const [taskFilter, setTaskFilter] = useState('all'); // 'all' | 'active' | 'done' | 'error'
  const [searchQuery, setSearchQuery] = useState('');
  const [expandedTaskJsonIds, setExpandedTaskJsonIds] = useState({});
  const [showCostTooltip, setShowCostTooltip] = useState(false);
  const [showTaskMenu, setShowTaskMenu] = useState(false);

  // --- Drafts Selection & Expansion ---
  const [selectedDraftIds, setSelectedDraftIds] = useState([]);
  const [expandedDraftId, setExpandedDraftId] = useState(null);
  const [draggedDraftIdx, setDraggedDraftIdx] = useState(null);
  const [isDraftDragOver, setIsDraftDragOver] = useState(false);

  // --- Modals & Popovers ---
  const [activeModal, setActiveModal] = useState(null); // 'settings' | 'library' | 'presets' | 'diagnostics' | 'publish_confirm' | 'batch_edit'
  const [settingsTab, setSettingsTab] = useState('credentials');
  const [focusApiKey, setFocusApiKey] = useState(false);
  const [playingTask, setPlayingTask] = useState(null);
  const [isVideoPlaying, setIsVideoPlaying] = useState(true);
  const [previewImage, setPreviewImage] = useState(null);
  const [showHelpMenu, setShowHelpMenu] = useState(false);
  const [showEditorMore, setShowEditorMore] = useState(false);

  // --- Presets Modal Internal State ---
  const [presetMode, setPresetMode] = useState('list'); // 'list' | 'edit'
  const [editingPreset, setEditingPreset] = useState(null);
  const [presetFormName, setPresetFormName] = useState('');
  const [presetFormText, setPresetFormText] = useState('');
  const [presetFormAssets, setPresetFormAssets] = useState([]);

  // --- Batch Edit Modal State ---
  const [batchModel, setBatchModel] = useState('SEED_MINI');
  const [batchResolution, setBatchResolution] = useState('720P');
  const [batchRatio, setBatchRatio] = useState('9:16');
  const [batchDuration, setBatchDuration] = useState(5);

  // --- Non-intrusive Toast Notification Stack ---
  const [toasts, setToasts] = useState([]);
  const pushToast = useCallback((message, type = 'info') => {
    const id = Date.now() + Math.random();
    setToasts((prev) => [...prev.slice(-3), { id, message, type }]);
    setTimeout(() => {
      setToasts((prev) => prev.filter((t) => t.id !== id));
    }, 3800);
  }, []);

  // --- Live Clock Ticker for Running Tasks & Queue Simulation ---
  useEffect(() => {
    const timer = setInterval(() => {
      setTasks((prev) => {
        let changed = false;
        const activeSlots = prev.filter((t) => STATUS_TABLE[t.status]?.holdsSlot).length;
        let availableSlots = Math.max(0, config.concurrency - activeSlots);

        const next = prev.map((t) => {
          // Tick running/submitting/timeout timers
          if (['running', 'submitting', 'timeout'].includes(t.status)) {
            changed = true;
            const nextSec = (t.elapsedSec || 0) + 1;
            // Simulate natural completion after ~15s of demo running if newly queued
            if (t.isDemoNew && nextSec >= 12) {
              const slug = slugify(t.prompt, 12);
              const fname = `${slug}_${t.id}.mp4`;
              pushToast(`任务 ${t.id} 生成完成`, 'success');
              return {
                ...t,
                status: 'done',
                elapsedSec: nextSec,
                files: [{ path: `2026-12-02/${fname}`, name: fname, bytes: 5180400, present: true }],
                filesMissing: false,
              };
            }
            return { ...t, elapsedSec: nextSec };
          }
          // Promote pending tasks if concurrency slots available & online
          if (t.status === 'pending' && availableSlots > 0 && scenario !== 'offline') {
            availableSlots -= 1;
            changed = true;
            return { ...t, status: 'running', elapsedSec: 1, isDemoNew: true };
          }
          return t;
        });
        return changed ? next : prev;
      });
    }, 1000);
    return () => clearInterval(timer);
  }, [config.concurrency, scenario, pushToast]);

  // --- Keyboard Shortcuts (Esc to close modals / Space to toggle player) ---
  useEffect(() => {
    const onKeyDown = (e) => {
      if (e.key === 'Escape') {
        if (previewImage) { setPreviewImage(null); return; }
        if (playingTask) { setPlayingTask(null); return; }
        if (activeModal) { setActiveModal(null); return; }
        setShowHelpMenu(false);
        setShowTaskMenu(false);
        setShowEditorMore(false);
        setShowCostTooltip(false);
      } else if (e.key === ' ' && playingTask) {
        e.preventDefault();
        setIsVideoPlaying((p) => !p);
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [activeModal, playingTask, previewImage]);

  // --- Splitter Drag Handlers ---
  useEffect(() => {
    const onMouseMove = (e) => {
      if (isDraggingH.current) {
        const clamped = Math.min(600, Math.max(280, e.clientX));
        setLeftWidth(clamped);
      } else if (isDraggingV.current && workspaceRef.current) {
        const rect = workspaceRef.current.getBoundingClientRect();
        const relY = e.clientY - rect.top;
        const ratio = Math.min(0.76, Math.max(0.32, relY / rect.height));
        setEditorSplitRatio(ratio);
      }
    };
    const onMouseUp = () => {
      isDraggingH.current = false;
      isDraggingV.current = false;
      document.body.style.cursor = '';
      document.body.style.userSelect = '';
    };
    window.addEventListener('mousemove', onMouseMove);
    window.addEventListener('mouseup', onMouseUp);
    return () => {
      window.removeEventListener('mousemove', onMouseMove);
      window.removeEventListener('mouseup', onMouseUp);
    };
  }, []);

  // ============================================================================
  // 3. COMPUTED METRICS & VALIDATION (TECH.md §2.15 & PRD §8)
  // ============================================================================

  const currentModelObj = useMemo(
    () => MODELS.find((m) => m.code === editorModel) || MODELS[0],
    [editorModel]
  );

  const currentUnitCost = useMemo(
    () => calcPrice(editorModel, editorResolution, editorDuration),
    [editorModel, editorResolution, editorDuration]
  );

  // Check out-of-bounds [img=N] references in prompt
  const promptImgRefs = useMemo(() => {
    const matches = [...editorPrompt.matchAll(/\[img=(\d+)\]/g)];
    return matches.map((m) => ({
      raw: m[0],
      index: parseInt(m[1], 10),
      valid: parseInt(m[1], 10) >= 1 && parseInt(m[1], 10) <= editorImages.length,
    }));
  }, [editorPrompt, editorImages.length]);

  const queueCounts = useMemo(() => {
    const total = tasks.length;
    const running = tasks.filter((t) => STATUS_TABLE[t.status]?.holdsSlot).length;
    const queued = tasks.filter((t) => t.status === 'pending').length;
    const finished = tasks.filter((t) => STATUS_TABLE[t.status]?.terminal).length;
    const spentTotal = tasks.reduce((acc, t) => acc + (t.spent || 0), 0);
    const remaining = running + queued;
    const etaMinutes = remaining > 0 ? Math.max(2, Math.ceil((remaining / config.concurrency) * 4.5)) : 0;
    return { total, running, queued, finished, spentTotal, remaining, etaMinutes };
  }, [tasks, config.concurrency]);

  const filteredTasks = useMemo(() => {
    return tasks.filter((t) => {
      if (taskFilter === 'active' && !['pending', 'submitting', 'running', 'timeout'].includes(t.status)) return false;
      if (taskFilter === 'done' && t.status !== 'done') return false;
      if (taskFilter === 'error' && !['failed', 'no_artifact', 'download_failed', 'expired', 'unresolved'].includes(t.status)) return false;
      if (searchQuery.trim()) {
        const q = searchQuery.toLowerCase();
        return t.prompt.toLowerCase().includes(q) || t.id.toLowerCase().includes(q);
      }
      return true;
    });
  }, [tasks, taskFilter, searchQuery]);

  const draftSummary = useMemo(() => {
    let totalPoints = 0;
    let unknownCount = 0;
    drafts.forEach((d) => {
      const p = calcPrice(d.model, d.resolution, d.duration);
      if (p == null) unknownCount += 1;
      else totalPoints += p;
    });
    return { count: drafts.length, totalPoints, unknownCount };
  }, [drafts]);

  // ============================================================================
  // 4. INTERACTION HANDLERS
  // ============================================================================

  // Model switching with PRD §3 auto-adaptation & explicit user notice
  const handleModelChange = (newCode) => {
    const target = MODELS.find((m) => m.code === newCode);
    if (!target) return;

    const changes = [];
    let nextRes = editorResolution;
    let nextRatio = editorRatio;
    let nextDur = editorDuration;
    let nextVoice = editorVoice;

    if (!target.resolutions.includes(nextRes)) {
      const fallback = target.resolutions.includes('720P') ? '720P' : target.resolutions[0];
      changes.push(`分辨率 ${nextRes} → ${fallback}`);
      nextRes = fallback;
    }
    if (!target.ratios.includes(nextRatio)) {
      const fallback = target.ratios.includes('9:16') ? '9:16' : target.ratios[0];
      changes.push(`比例 ${nextRatio} → ${fallback}`);
      nextRatio = fallback;
    }
    if (!target.durations.includes(nextDur)) {
      const fallback = target.durations.includes(5) ? 5 : target.durations[0];
      changes.push(`时长 ${nextDur}s → ${fallback}s`);
      nextDur = fallback;
    }
    if (!target.hasVoice && nextVoice) {
      nextVoice = false;
      changes.push('语音已关闭（该模型不支持）');
    }

    setEditorModel(newCode);
    setEditorResolution(nextRes);
    setEditorRatio(nextRatio);
    setEditorDuration(nextDur);
    setEditorVoice(nextVoice);
    setValidationErrors([]);

    if (changes.length > 0) {
      setModelAdaptNotice(`已切换至 ${target.name}，自动调整：${changes.join('，')}`);
    } else {
      setModelAdaptNotice(null);
    }
  };

  // Add image to Composer slot (admit check)
  const handleAddImageToSlot = (asset) => {
    if (editorImages.length >= currentModelObj.maxImages) {
      pushToast(`该模型最多 ${currentModelObj.maxImages} 张图，当前已满`, 'error');
      return;
    }
    const totalBytes = editorImages.reduce((s, a) => s + a.sizeBytes, 0) + asset.sizeBytes;
    if (totalBytes > 150 * 1024 * 1024) {
      pushToast('这条素材合计超过 150 MB 上限', 'error');
      return;
    }
    setEditorImages((prev) => [...prev, { ...asset, uid: Date.now() + Math.random() }]);
    setValidationErrors([]);
  };

  // Remove image from Composer slot & automatically renumber [img=N] chips (PRD §4)
  const handleRemoveEditorImage = (removeIdx) => {
    const removedOneBased = removeIdx + 1;
    setEditorImages((prev) => prev.filter((_, idx) => idx !== removeIdx));
    setEditorPrompt((prev) =>
      prev.replace(/\[img=(\d+)\]/g, (match, numStr) => {
        const n = parseInt(numStr, 10);
        if (n > removedOneBased) return `[img=${n - 1}]`;
        return match; // If n === removedOneBased, stays [img=N] and turns red if out of bounds!
      })
    );
  };

  // Reorder images in Composer slot
  const handleImageDrop = (targetIdx) => {
    if (draggedImgIdx === null || draggedImgIdx === targetIdx) return;
    setEditorImages((prev) => {
      const next = [...prev];
      const [moved] = next.splice(draggedImgIdx, 1);
      next.splice(targetIdx, 0, moved);
      return next;
    });
    setDraggedImgIdx(null);
  };

  // Insert [img=N] chip into prompt
  const insertImgChip = (oneBasedIndex) => {
    setEditorPrompt((prev) => {
      const sep = prev.length > 0 && !prev.endsWith(' ') ? ' ' : '';
      return `${prev}${sep}[img=${oneBasedIndex}] `;
    });
  };

  // Collect all validation errors at once (TECH.md §2.15 `collect`)
  const validateComposer = () => {
    const errs = [];
    if (scenario === 'no_key') {
      errs.push('请先在设置中填写 Linkfox API Key');
    }
    if (scenario === 'catalog_failed') {
      errs.push('模型目录拉取失败，当前无法校验参数');
    }
    if (editorImages.length === 0) {
      errs.push('参考图：至少需要添加 1 张图片');
    }
    if (editorImages.length > currentModelObj.maxImages) {
      errs.push(`参考图：${currentModelObj.name} 最多支持 ${currentModelObj.maxImages} 张，当前 ${editorImages.length} 张`);
    }
    if (!editorPrompt.trim()) {
      errs.push('提示词：不能为空');
    }
    const badRefs = promptImgRefs.filter((r) => !r.valid);
    if (badRefs.length > 0) {
      errs.push(`提示词引用越界：${badRefs.map((b) => b.raw).join('、')}（当前共 ${editorImages.length} 张图）`);
    }
    if (!currentModelObj.resolutions.includes(editorResolution)) {
      errs.push(`分辨率：${currentModelObj.name} 不支持 ${editorResolution}，可选 ${currentModelObj.resolutions.join(' / ')}`);
    }
    if (!currentModelObj.ratios.includes(editorRatio)) {
      errs.push(`比例：${currentModelObj.name} 不支持 ${editorRatio}，可选 ${currentModelObj.ratios.join(' / ')}`);
    }
    if (!currentModelObj.durations.includes(editorDuration)) {
      errs.push(`时长：${currentModelObj.name} 不支持 ${editorDuration}s，可选 ${currentModelObj.durations.map((d) => `${d}s`).join(' / ')}`);
    }
    return errs;
  };

  // Enqueue or Save Edited Draft
  const handleEnqueueOrSave = () => {
    const errs = validateComposer();
    if (errs.length > 0) {
      setValidationErrors(errs);
      return;
    }
    setValidationErrors([]);

    if (editingDraftId) {
      setDrafts((prev) =>
        prev.map((d) =>
          d.id === editingDraftId
            ? {
                ...d,
                prompt: editorPrompt.trim(),
                model: editorModel,
                resolution: editorResolution,
                ratio: editorRatio,
                duration: editorDuration,
                voice: editorVoice,
                images: [...editorImages],
              }
            : d
        )
      );
      pushToast('已保存对该条待发的修改', 'success');
      exitEditMode(true);
    } else {
      const newDraft = {
        id: randomHex8(),
        prompt: editorPrompt.trim(),
        model: editorModel,
        resolution: editorResolution,
        ratio: editorRatio,
        duration: editorDuration,
        voice: editorVoice,
        images: [...editorImages],
      };
      setDrafts((prev) => [...prev, newDraft]);
      pushToast('已加入待发队列', 'success');
      if (config.clearEditorAfterQueue) {
        setEditorPrompt('');
      }
    }
  };

  const exitEditMode = (clearFields = true) => {
    setEditingDraftId(null);
    setValidationErrors([]);
    if (clearFields) {
      setEditorPrompt('');
      setEditorImages([]);
    }
  };

  // Load draft into Composer (Edit Mode)
  const loadDraftIntoEditMode = (draft) => {
    setEditingDraftId(draft.id);
    setEditorPrompt(draft.prompt);
    setEditorModel(draft.model);
    setEditorResolution(draft.resolution);
    setEditorRatio(draft.ratio);
    setEditorDuration(draft.duration);
    setEditorVoice(draft.voice);
    setEditorImages([...draft.images]);
    setValidationErrors([]);
    setModelAdaptNotice(null);
  };

  // Load any Task Center record into Composer (Clone into New Mode)
  const loadTaskIntoComposer = (task) => {
    setEditingDraftId(null);
    setEditorPrompt(task.prompt);
    setEditorModel(task.model);
    setEditorResolution(task.resolution);
    setEditorRatio(task.ratio);
    setEditorDuration(task.duration);
    setEditorVoice(task.voice);
    setEditorImages([...task.images]);
    setValidationErrors([]);
    pushToast(`已将 ${task.id} 的参数与提示词载入编辑区`, 'info');
  };

  // Publish Drafts -> Task Center
  const handlePublishConfirm = () => {
    if (scenario === 'offline') {
      pushToast('当前离线，不能发布。恢复网络后重试', 'error');
      setActiveModal(null);
      return;
    }
    if (drafts.length === 0) return;

    const batchId = randomHex8();
    const newTasks = drafts.map((d, idx) => {
      const cost = calcPrice(d.model, d.resolution, d.duration) || 0;
      return {
        id: d.id,
        batchId,
        status: 'pending',
        prompt: d.prompt,
        model: d.model,
        resolution: d.resolution,
        ratio: d.ratio,
        duration: d.duration,
        voice: d.voice,
        images: d.images,
        files: [],
        filesMissing: false,
        lost: false,
        unitCost: cost,
        spent: cost,
        elapsedSec: 0,
        error: null,
        attemptCount: 0,
        createdAt: Date.now() + idx,
      };
    });

    setTasks((prev) => [...newTasks, ...prev]);
    setDrafts([]);
    setSelectedDraftIds([]);
    if (editingDraftId) exitEditMode(true);
    setActiveModal(null);
    pushToast(`已发布 ${newTasks.length} 条任务（批次 ${batchId}），开始自动排队生成`, 'success');
  };

  // First-time onboarding: "先看示例" (PRD §第一次打开)
  const handleTryExample = () => {
    const exampleAsset = SAMPLE_ASSETS[5];
    const examplePrompt = '镜头缓慢推进，人物转头看镜头，自然光';
    setEditorImages([exampleAsset]);
    setEditorPrompt(examplePrompt);
    setEditorModel(config.defaultModel);
    setEditorResolution(config.defaultResolution);
    setEditorRatio(config.defaultRatio);
    setEditorDuration(config.defaultDuration);
    setDrafts((prev) => [
      ...prev,
      {
        id: randomHex8(),
        prompt: examplePrompt,
        model: config.defaultModel,
        resolution: config.defaultResolution,
        ratio: config.defaultRatio,
        duration: config.defaultDuration,
        voice: false,
        images: [exampleAsset],
      },
    ]);
    if (scenario === 'no_key') setScenario('normal');
    pushToast('已添加示例图与提示词到编辑区及待发（未花钱）', 'info');
  };

  // Import sample JSONL batch
  const handleImportSampleJsonl = () => {
    const imported = [
      {
        id: randomHex8(),
        prompt: '精华液滴落特写，水波纹慢动作扩散，通透清澈光感',
        model: 'GEMINI_OMNI_FLASH_1_1',
        resolution: '720P',
        ratio: '9:16',
        duration: 5,
        voice: false,
        images: [SAMPLE_ASSETS[0]],
      },
      {
        id: randomHex8(),
        prompt: '智能手表表带卡扣特写，极简金属质感，浅景深',
        model: 'SEED_MINI',
        resolution: '720P',
        ratio: '9:16',
        duration: 5,
        voice: false,
        images: [SAMPLE_ASSETS[1]],
      },
    ];
    setDrafts((prev) => [...prev, ...imported]);
    pushToast('已从 prompts.jsonl 导入 2 条任务至待发队列', 'success');
  };

  // Export drafts as .jsonl
  const handleExportJsonl = () => {
    const targetList = selectedDraftIds.length > 0
      ? drafts.filter((d) => selectedDraftIds.includes(d.id))
      : drafts;
    if (targetList.length === 0) return;

    const lines = targetList.map((d) =>
      JSON.stringify({
        prompt: d.prompt,
        model: d.model,
        resolution: d.resolution,
        ratio: d.ratio,
        duration: d.duration,
        images: d.images.map((img) => `D:/library/${img.name}`),
        voice: d.voice,
      })
    ).join('\n');

    const blob = new Blob([lines], { type: 'application/x-jsonlines' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = `queue_${new Date().toISOString().slice(0, 10)}.jsonl`;
    a.click();
    URL.revokeObjectURL(url);
    pushToast(`已导出 ${targetList.length} 条记录为 queue.jsonl`, 'success');
  };

  // Batch delete in Task Center (skips slot-holding tasks per PRD §12)
  const handleBatchDeleteTasks = () => {
    let deletedCount = 0;
    let skippedCount = 0;
    setTasks((prev) =>
      prev.filter((t) => {
        if (STATUS_TABLE[t.status]?.holdsSlot) {
          skippedCount += 1;
          return true;
        }
        deletedCount += 1;
        return false;
      })
    );
    setShowTaskMenu(false);
    pushToast(`已删除 ${deletedCount} 条记录，跳过 ${skippedCount} 条（上游还在跑）`, 'info');
  };

  // Single task actions
  const handleRetryTask = (task) => {
    if (scenario === 'offline') {
      pushToast('当前离线，需要网络才能重试', 'error');
      return;
    }
    const cost = calcPrice(task.model, task.resolution, task.duration) || task.unitCost;
    setTasks((prev) =>
      prev.map((t) =>
        t.id === task.id
          ? {
              ...t,
              status: 'pending',
              error: null,
              files: [],
              filesMissing: false,
              lost: false,
              elapsedSec: 0,
              spent: (t.spent || 0) + cost,
            }
          : t
      )
    );
    pushToast(`已重新提交 ${task.id}（预计消耗 ${cost} 点）`, 'info');
  };

  const handleRedownloadTask = (task) => {
    if (scenario === 'offline') {
      pushToast('当前离线，需要网络才能重新下载', 'error');
      return;
    }
    const fname = `${slugify(task.prompt, 12)}_${task.id}.mp4`;
    setTasks((prev) =>
      prev.map((t) =>
        t.id === task.id
          ? {
              ...t,
              status: 'done',
              error: null,
              filesMissing: false,
              lost: false,
              files: [{ path: `2026-12-02/${fname}`, name: fname, bytes: 5340120, present: true }],
            }
          : t
      )
    );
    pushToast(`已免费重新下载产物 ${fname}`, 'success');
  };

  const handleMarkLost = (taskId) => {
    setTasks((prev) =>
      prev.map((t) => (t.id === taskId ? { ...t, lost: true, filesMissing: false } : t))
    );
    pushToast(`已将 ${taskId} 标记为丢失，不再提示`, 'info');
  };

  // ============================================================================
  // 5. RENDER HELPERS
  // ============================================================================

  // Render prompt text with inline interactive [img=N] chips
  const renderPromptWithChips = (text, imageCount) => {
    const parts = text.split(/(\[img=\d+\])/g);
    return parts.map((part, idx) => {
      const m = part.match(/^\[img=(\d+)\]$/);
      if (!m) return <span key={idx}>{part}</span>;
      const num = parseInt(m[1], 10);
      const isValid = num >= 1 && num <= imageCount;
      return (
        <span
          key={idx}
          title={isValid ? `引用第 ${num} 张参考图` : `越界引用：当前只有 ${imageCount} 张图`}
          className={`inline-flex items-center px-1.5 py-0.2 mx-0.5 rounded text-[11px] font-medium align-baseline transition-colors ${
            isValid
              ? 'bg-blue-500/12 text-blue-600 border border-blue-500/25'
              : 'bg-red-500/15 text-red-600 border border-red-500/35'
          }`}
        >
          图 {num}
        </span>
      );
    });
  };

  const getStatusBadge = (status) => {
    const info = STATUS_TABLE[status] || STATUS_TABLE.pending;
    const styles = {
      neutral: 'bg-zinc-100 text-zinc-700 border-zinc-200/80',
      slate:   'bg-slate-100 text-slate-700 border-slate-200/80',
      blue:    'bg-blue-50 text-blue-600 border-blue-200/70',
      amber:   'bg-amber-50 text-amber-700 border-amber-200/80',
      red:     'bg-red-50 text-red-600 border-red-200/70',
      green:   'bg-emerald-50 text-emerald-700 border-emerald-200/70',
      gray:    'bg-zinc-100 text-zinc-500 border-zinc-200/70',
    };
    const dotColors = {
      neutral: 'bg-zinc-400',
      slate:   'bg-slate-400',
      blue:    'bg-blue-500 animate-pulse',
      amber:   'bg-amber-500',
      red:     'bg-red-500',
      green:   'bg-emerald-500',
      gray:    'bg-zinc-400',
    };
    return (
      <span className={`inline-flex items-center gap-1.5 px-2 py-0.5 rounded-full text-[11px] font-medium border ${styles[info.tone]}`}>
        <span className={`w-1.5 h-1.5 rounded-full ${dotColors[info.tone]}`} />
        {info.label}
      </span>
    );
  };

  // ============================================================================
  // 6. MAIN RENDER
  // ============================================================================

  return (
    <div className="h-screen w-screen overflow-hidden bg-[#ECECEE] text-[#1D1D1F] flex flex-col select-none antialiased" style={{ fontFamily: '-apple-system, BlinkMacSystemFont, "SF Pro Text", "SF Pro Display", "PingFang SC", "Hiragino Sans GB", sans-serif' }}>
      
      {/* =====================================================================
          TOP MACOS UNIFIED TOOLBAR / TITLEBAR
      ====================================================================== */}
      <header className="h-12 shrink-0 bg-white/80 backdrop-blur-xl border-b border-black/[0.08] px-4 flex items-center justify-between z-30">
        {/* Left: macOS Traffic Lights + App Identity */}
        <div className="flex items-center gap-4">
          <div className="flex items-center gap-2 group" title="Tauri 2 Native Window">
            <span className="w-3 h-3 rounded-full bg-[#FF5F57] border border-black/10 shadow-inner" />
            <span className="w-3 h-3 rounded-full bg-[#FEBC2E] border border-black/10 shadow-inner" />
            <span className="w-3 h-3 rounded-full bg-[#28C840] border border-black/10 shadow-inner" />
          </div>

          <div className="h-4 w-[1px] bg-black/[0.08]" />

          <div className="flex items-center gap-2.5">
            <div className="w-6 h-6 rounded-[7px] bg-gradient-to-br from-[#007AFF] to-[#5856D6] flex items-center justify-center shadow-sm text-white">
              <Film className="w-3.5 h-3.5" />
            </div>
            <span className="text-[13.5px] font-semibold tracking-tight text-[#1D1D1F] tabular-nums">
              link-video
              {queueCounts.running > 0 && (
                <span className="text-[#007AFF] font-medium"> · {queueCounts.running} 在跑</span>
              )}
            </span>
          </div>

          {/* Demo Scenario Switcher Pill (Allows instant preview of PRD edge cases) */}
          <div className="hidden md:flex items-center bg-black/[0.04] p-0.5 rounded-lg border border-black/[0.05] text-[11px]">
            {[
              { id: 'normal', label: '正常模式' },
              { id: 'no_key', label: '首次无 Key' },
              { id: 'catalog_failed', label: '目录异常' },
              { id: 'offline', label: '离线状态' },
            ].map((item) => (
              <button
                key={item.id}
                onClick={() => setScenario(item.id)}
                className={`px-2 py-0.5 rounded-md transition-all ${
                  scenario === item.id
                    ? 'bg-white text-[#1D1D1F] font-medium shadow-xs'
                    : 'text-[#86868B] hover:text-[#1D1D1F]'
                }`}
              >
                {item.label}
              </button>
            ))}
          </div>
        </div>

        {/* Right: Quick Utilities (素材库 / 预设 / 设置 / 帮助▾) */}
        <div className="flex items-center gap-1.5 relative">
          <button
            onClick={() => setActiveModal('library')}
            className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg text-[12.5px] font-medium text-[#1D1D1F]/80 hover:text-[#1D1D1F] hover:bg-black/[0.05] active:bg-black/[0.08] transition-colors"
          >
            <ImageIcon className="w-3.5 h-3.5 text-[#007AFF]" />
            <span>素材库</span>
            <span className="text-[11px] text-[#86868B] tabular-nums">({library.length})</span>
          </button>

          <button
            onClick={() => { setPresetMode('list'); setActiveModal('presets'); }}
            className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg text-[12.5px] font-medium text-[#1D1D1F]/80 hover:text-[#1D1D1F] hover:bg-black/[0.05] active:bg-black/[0.08] transition-colors"
          >
            <Bookmark className="w-3.5 h-3.5 text-[#5856D6]" />
            <span>预设</span>
            <span className="text-[11px] text-[#86868B] tabular-nums">({presets.length})</span>
          </button>

          <div className="h-4 w-[1px] bg-black/[0.08] mx-0.5" />

          <button
            onClick={() => { setFocusApiKey(false); setActiveModal('settings'); }}
            className="inline-flex items-center gap-1.5 px-2.5 py-1.5 rounded-lg text-[12.5px] font-medium text-[#1D1D1F]/80 hover:text-[#1D1D1F] hover:bg-black/[0.05] active:bg-black/[0.08] transition-colors"
          >
            <Settings className="w-3.5 h-3.5 text-[#6E6E73]" />
            <span>设置</span>
          </button>

          <div className="relative">
            <button
              onClick={() => setShowHelpMenu((v) => !v)}
              className="inline-flex items-center gap-1 px-2.5 py-1.5 rounded-lg text-[12.5px] font-medium text-[#1D1D1F]/80 hover:text-[#1D1D1F] hover:bg-black/[0.05] active:bg-black/[0.08] transition-colors"
            >
              <HelpCircle className="w-3.5 h-3.5 text-[#6E6E73]" />
              <span>帮助</span>
              <ChevronDown className="w-3 h-3 text-[#86868B]" />
            </button>

            {showHelpMenu && (
              <div className="absolute right-0 mt-1.5 w-48 bg-white/95 backdrop-blur-2xl rounded-xl shadow-xl border border-black/[0.08] py-1.5 z-50 text-[12.5px]">
                <button
                  onClick={() => { setShowHelpMenu(false); setActiveModal('diagnostics'); }}
                  className="w-full px-3 py-1.5 text-left hover:bg-[#007AFF] hover:text-white flex items-center gap-2 transition-colors"
                >
                  <ShieldAlert className="w-3.5 h-3.5" />
                  <span>诊断信息</span>
                </button>
                <button
                  onClick={() => { setShowHelpMenu(false); pushToast('已打开日志目录：~/Library/Application Support/link-video/logs', 'info'); }}
                  className="w-full px-3 py-1.5 text-left hover:bg-[#007AFF] hover:text-white flex items-center gap-2 transition-colors"
                >
                  <FileText className="w-3.5 h-3.5" />
                  <span>打开日志目录</span>
                </button>
                <button
                  onClick={() => { setShowHelpMenu(false); pushToast('已打开输出目录：~/Library/Application Support/link-video/output', 'info'); }}
                  className="w-full px-3 py-1.5 text-left hover:bg-[#007AFF] hover:text-white flex items-center gap-2 transition-colors"
                >
                  <FolderOpen className="w-3.5 h-3.5" />
                  <span>打开输出目录</span>
                </button>
                <div className="my-1 border-t border-black/[0.06]" />
                <button
                  onClick={() => { setShowHelpMenu(false); setShowCrashBanner((v) => !v); }}
                  className="w-full px-3 py-1.5 text-left hover:bg-[#007AFF] hover:text-white flex items-center gap-2 transition-colors"
                >
                  <RotateCcw className="w-3.5 h-3.5" />
                  <span>{showCrashBanner ? '隐藏异常恢复条' : '模拟异常重启提示'}</span>
                </button>
                <button
                  onClick={() => { setShowHelpMenu(false); pushToast('link-video v0.1.0 · Tauri 2 + Rust + React', 'info'); }}
                  className="w-full px-3 py-1.5 text-left hover:bg-[#007AFF] hover:text-white flex items-center gap-2 transition-colors"
                >
                  <Info className="w-3.5 h-3.5" />
                  <span>关于 link-video</span>
                </button>
              </div>
            )}
          </div>
        </div>
      </header>

      {/* =====================================================================
          CONTEXTUAL GLOBAL BANNERS (Offline / Abnormal Exit Recovery)
      ====================================================================== */}
      {scenario === 'offline' && (
        <div className="bg-[#F5F5F7] border-b border-black/[0.08] px-4 py-1.5 flex items-center justify-between text-[12px] text-[#515154]">
          <div className="flex items-center gap-2">
            <span className="w-2 h-2 rounded-full bg-[#86868B]" />
            <span className="font-medium text-[#1D1D1F]">离线</span>
            <span>· 历史记录和待发正常可用，发布、下载与重试需要联网</span>
          </div>
          <button
            onClick={() => setScenario('normal')}
            className="text-[#007AFF] hover:underline font-medium"
          >
            恢复联网
          </button>
        </div>
      )}

      {showCrashBanner && (
        <div className="bg-amber-50/95 border-b border-amber-200/80 px-4 py-2 flex items-start justify-between text-[12px] text-amber-900">
          <div className="flex items-start gap-2.5">
            <AlertTriangle className="w-4 h-4 text-amber-600 shrink-0 mt-0.5" />
            <div>
              <p className="font-semibold">上次运行异常结束（没有正常退出记录）</p>
              <p className="text-amber-800/90 mt-0.5 tabular-nums">
                最后一条日志：<code className="bg-amber-100/80 px-1 rounded">04:12:36 submit a3f9c1e2</code> · 有 1 条任务停在「提交中」，已回退为「排队中」（注意：若服务端已建单，重提可能会再次扣点）
              </p>
            </div>
          </div>
          <button onClick={() => setShowCrashBanner(false)} className="text-amber-700 hover:text-amber-950 p-1">
            <X className="w-3.5 h-3.5" />
          </button>
        </div>
      )}

      {/* =====================================================================
          MAIN SPLIT WORKSPACE (Left: Task Center | Right: Composer + Drafts)
      ====================================================================== */}
      <div className="flex-1 flex overflow-hidden">
        
        {/* -------------------------------------------------------------------
            LEFT PANE: 任务中心 (Task Center)
        -------------------------------------------------------------------- */}
        <aside
          style={{ width: `${leftWidth}px` }}
          className="shrink-0 bg-[#F6F6F8]/95 backdrop-blur-xl border-r border-black/[0.08] flex flex-col overflow-hidden"
        >
          {/* Task Center Header & Live Summary */}
          <div className="p-3.5 pb-2.5 border-b border-black/[0.06]">
            <div className="flex items-center justify-between">
              <h2 className="text-[14px] font-semibold tracking-tight text-[#1D1D1F]">任务中心</h2>
              <div className="relative">
                <button
                  onClick={() => setShowTaskMenu((v) => !v)}
                  className="p-1 rounded-md text-[#6E6E73] hover:text-[#1D1D1F] hover:bg-black/[0.05] transition-colors"
                  title="任务中心操作"
                >
                  <MoreHorizontal className="w-4 h-4" />
                </button>
                {showTaskMenu && (
                  <div className="absolute right-0 mt-1 w-44 bg-white/95 backdrop-blur-xl rounded-xl shadow-lg border border-black/[0.08] py-1 z-40 text-[12px]">
                    <button
                      onClick={handleBatchDeleteTasks}
                      className="w-full px-3 py-1.5 text-left text-red-600 hover:bg-red-50 flex items-center gap-2"
                    >
                      <Trash2 className="w-3.5 h-3.5" />
                      <span>批量删除已结束任务</span>
                    </button>
                  </div>
                )}
              </div>
            </div>

            {/* Tabular-nums Summary Line + Cost Estimate (?) */}
            <div className="mt-1.5 flex items-center flex-wrap gap-x-1.5 gap-y-1 text-[11.5px] text-[#6E6E73] tabular-nums">
              <span>{queueCounts.total} 条</span>
              <span>·</span>
              <span className={queueCounts.running > 0 ? 'text-[#007AFF] font-medium' : ''}>{queueCounts.running} 在跑</span>
              <span>·</span>
              <span>{queueCounts.queued} 排队</span>
              <span>·</span>
              <span>{queueCounts.finished} 已结束</span>
              <span>·</span>
              <span className="inline-flex items-center gap-1 text-[#1D1D1F] font-medium relative">
                已花约 {queueCounts.spentTotal} 点
                <button
                  onClick={() => setShowCostTooltip((v) => !v)}
                  className="text-[#86868B] hover:text-[#007AFF] transition-colors"
                  title="点数估算说明"
                >
                  <QuestionIcon className="w-3.5 h-3.5" />
                </button>
                {showCostTooltip && (
                  <div className="absolute left-0 top-6 w-64 p-3 rounded-xl bg-white shadow-xl border border-black/[0.08] text-[11.5px] text-[#424245] font-normal leading-relaxed z-50">
                    <p className="font-semibold text-[#1D1D1F] mb-1">这是按目录价算出来的估算值</p>
                    <p>实际扣费以上游账单为准，可能因上游调价、按实际时长计费或账号折扣产生差异。重试过的任务会累计多次尝试点数。</p>
                  </div>
                )}
              </span>
            </div>

            {/* Dynamic ETA Bar when running */}
            {queueCounts.running > 0 && (
              <div
                className="mt-1.5 inline-flex items-center gap-1.5 text-[11px] text-[#007AFF] bg-[#007AFF]/[0.07] px-2 py-0.5 rounded-md tabular-nums"
                title="按本机已完成任务的实测耗时中位数估算，受上游负载影响可能波动"
              >
                <Clock className="w-3 h-3" />
                <span>预计还需约 {queueCounts.etaMinutes} 分钟</span>
              </div>
            )}

            {/* Segmented Filter + Search Input */}
            <div className="mt-2.5 flex items-center gap-2">
              <div className="flex bg-black/[0.05] p-0.5 rounded-lg text-[11.5px] shrink-0">
                {[
                  { id: 'all', label: '全部' },
                  { id: 'active', label: '进行中' },
                  { id: 'done', label: '已完成' },
                  { id: 'error', label: '异常' },
                ].map((tab) => (
                  <button
                    key={tab.id}
                    onClick={() => setTaskFilter(tab.id)}
                    className={`px-2 py-1 rounded-md transition-all ${
                      taskFilter === tab.id
                        ? 'bg-white text-[#1D1D1F] font-medium shadow-xs'
                        : 'text-[#6E6E73] hover:text-[#1D1D1F]'
                    }`}
                  >
                    {tab.label}
                  </button>
                ))}
              </div>

              <div className="relative flex-1 min-w-0">
                <Search className="w-3.5 h-3.5 text-[#86868B] absolute left-2.5 top-1/2 -translate-y-1/2 pointer-events-none" />
                <input
                  type="text"
                  value={searchQuery}
                  onChange={(e) => setSearchQuery(e.target.value)}
                  placeholder="搜索提示词 / 短码"
                  className="w-full pl-7 pr-2 py-1 bg-white/90 border border-black/[0.08] rounded-lg text-[12px] placeholder-[#86868B] focus:outline-none focus:border-[#007AFF] focus:ring-2 focus:ring-[#007AFF]/15 transition-all"
                />
              </div>
            </div>
          </div>

          {/* Task Cards List */}
          <div className="flex-1 overflow-y-auto p-3 space-y-2.5">
            {filteredTasks.length === 0 ? (
              <div className="h-full flex flex-col items-center justify-center text-center px-6 py-12">
                <div className="w-10 h-10 rounded-2xl bg-black/[0.04] flex items-center justify-center text-[#86868B] mb-2.5">
                  <Film className="w-5 h-5" />
                </div>
                <p className="text-[12.5px] font-medium text-[#424245]">
                  {tasks.length === 0 ? '还没有任务' : '没有匹配的记录'}
                </p>
                <p className="text-[11.5px] text-[#86868B] mt-1">
                  {tasks.length === 0 ? '在右边填好一条，加入待发并点「发布」' : '尝试切换筛选条件或清空搜索词'}
                </p>
              </div>
            ) : (
              filteredTasks.map((task) => {
                const statusInfo = STATUS_TABLE[task.status] || STATUS_TABLE.pending;
                const modelObj = MODELS.find((m) => m.code === task.model);
                const hasPlayableFile = task.status === 'done' && task.files.length > 0 && task.files[0].present && !task.filesMissing;
                const isMissingVideo = (['done', 'download_failed', 'no_artifact', 'failed', 'expired'].includes(task.status)) && !hasPlayableFile && !task.lost;
                const isJsonExpanded = !!expandedTaskJsonIds[task.id];

                return (
                  <div
                    key={task.id}
                    className="group bg-white rounded-[12px] p-3 border border-black/[0.07] shadow-[0_1px_3px_rgba(0,0,0,0.03)] hover:shadow-[0_4px_12px_rgba(0,0,0,0.06)] hover:border-black/[0.12] transition-all"
                  >
                    {/* Card Top Row: Status + Timer + 8-hex Short ID */}
                    <div className="flex items-center justify-between gap-2 mb-2">
                      <div className="flex items-center gap-2">
                        {getStatusBadge(task.status)}
                        {(['running', 'submitting', 'timeout', 'done'].includes(task.status)) && (
                          <span className="text-[11.5px] text-[#6E6E73] font-mono tabular-nums">
                            {formatDurationTimer(task.elapsedSec || 0)}
                          </span>
                        )}
                      </div>
                      <span className="text-[11px] font-mono text-[#86868B] bg-black/[0.03] px-1.5 py-0.5 rounded tabular-nums">
                        {task.id}
                      </span>
                    </div>

                    {/* Card Middle: Thumbnail / Video Cover + 2-Line Clamped Prompt */}
                    <div className="flex gap-2.5">
                      <div
                        onClick={() => {
                          if (hasPlayableFile) {
                            setPlayingTask(task);
                            setIsVideoPlaying(true);
                          } else if (task.images?.[0]) {
                            setPreviewImage(task.images[0]);
                          }
                        }}
                        className={`w-14 h-14 rounded-lg shrink-0 overflow-hidden border border-black/[0.08] relative flex items-center justify-center bg-[#F5F5F7] ${
                          hasPlayableFile || task.images?.[0] ? 'cursor-pointer' : ''
                        }`}
                      >
                        {hasPlayableFile ? (
                          <>
                            <img src={task.images?.[0]?.url} alt="" className="w-full h-full object-cover" />
                            <div className="absolute inset-0 bg-black/25 flex items-center justify-center group-hover:bg-black/35 transition-colors">
                              <div className="w-6 h-6 rounded-full bg-white/95 flex items-center justify-center shadow">
                                <Play className="w-3 h-3 text-[#1D1D1F] fill-current ml-0.5" />
                              </div>
                            </div>
                          </>
                        ) : isMissingVideo ? (
                          <div className="flex flex-col items-center justify-center text-[#86868B] p-1 text-center" title="本地视频文件不在">
                            <Film className="w-4 h-4 opacity-50" />
                            <span className="text-[9px] mt-0.5 leading-tight">无本地片</span>
                          </div>
                        ) : task.images?.[0] ? (
                          <img src={task.images[0].url} alt="" className="w-full h-full object-cover" />
                        ) : (
                          <ImageIcon className="w-4 h-4 text-[#86868B]" />
                        )}

                        {task.images?.length > 1 && (
                          <span className="absolute bottom-0.5 right-0.5 px-1 rounded bg-black/65 text-white text-[9.5px] font-medium tabular-nums">
                            +{task.images.length - 1}
                          </span>
                        )}
                      </div>

                      <div className="flex-1 min-w-0">
                        <p
                          className="text-[12.5px] text-[#1D1D1F] leading-[1.4] line-clamp-2"
                          title={task.prompt}
                        >
                          {renderPromptWithChips(task.prompt, task.images?.length || 0)}
                        </p>
                        <div className="mt-1.5 flex items-center flex-wrap gap-x-1.5 text-[11px] text-[#86868B] tabular-nums">
                          <span className="text-[#515154] font-medium">{modelObj?.name || task.model}</span>
                          <span>·</span>
                          <span>{task.resolution}</span>
                          <span>·</span>
                          <span>{task.ratio}</span>
                          <span>·</span>
                          <span>{task.duration}s</span>
                          <span>·</span>
                          <span>{task.spent} 点</span>
                        </div>
                      </div>
                    </div>

                    {/* Error Message & Expandable Raw Upstream JSON (PRD §14) */}
                    {task.error && (
                      <div className="mt-2.5 pt-2 border-t border-black/[0.05]">
                        <div className="flex items-center justify-between gap-2 text-[11.5px] text-red-600">
                          <span className="truncate">{task.error.message}</span>
                          {task.error.detail && (
                            <button
                              onClick={() =>
                                setExpandedTaskJsonIds((prev) => ({ ...prev, [task.id]: !prev[task.id] }))
                              }
                              className="shrink-0 text-[11px] text-[#6E6E73] hover:text-[#1D1D1F] underline"
                            >
                              {isJsonExpanded ? '收起原文' : '查看上游原文'}
                            </button>
                          )}
                        </div>
                        {isJsonExpanded && task.error.detail && (
                          <pre className="mt-1.5 p-2 rounded-lg bg-[#F5F5F7] text-[10.5px] font-mono text-[#424245] overflow-x-auto select-text border border-black/[0.06]">
                            {task.error.detail}
                          </pre>
                        )}
                      </div>
                    )}

                    {/* Action Footer (Strictly derived from status & file presence per TECH.md §2.4) */}
                    <div className="mt-2.5 pt-2 border-t border-black/[0.05] flex items-center justify-between gap-1">
                      <div className="flex items-center gap-1 flex-wrap">
                        {hasPlayableFile && (
                          <>
                            <button
                              onClick={() => { setPlayingTask(task); setIsVideoPlaying(true); }}
                              className="px-2 py-1 rounded-md bg-[#007AFF]/10 text-[#007AFF] hover:bg-[#007AFF]/15 text-[11px] font-medium inline-flex items-center gap-1 transition-colors"
                            >
                              <Play className="w-3 h-3 fill-current" />
                              <span>播放</span>
                            </button>
                            <button
                              onClick={() => pushToast(`已在访达中定位：${task.files[0].path}`, 'info')}
                              className="px-2 py-1 rounded-md hover:bg-black/[0.05] text-[#515154] text-[11px] inline-flex items-center gap-1 transition-colors"
                            >
                              <FolderOpen className="w-3 h-3" />
                              <span>文件夹</span>
                            </button>
                            <button
                              onClick={() => {
                                if (task.images?.[0]) {
                                  setLibrary((prev) => [
                                    { ...task.images[0], id: `lib_${Date.now()}`, name: `产物_${task.id}.jpg` },
                                    ...prev,
                                  ]);
                                  pushToast('已存入素材库', 'success');
                                }
                              }}
                              className="px-2 py-1 rounded-md hover:bg-black/[0.05] text-[#515154] text-[11px] inline-flex items-center gap-1 transition-colors"
                            >
                              <Archive className="w-3 h-3" />
                              <span>存库</span>
                            </button>
                          </>
                        )}

                        {isMissingVideo && (
                          <>
                            <button
                              onClick={() => handleRedownloadTask(task)}
                              disabled={scenario === 'offline'}
                              title={scenario === 'offline' ? '需要网络' : '免费重新向服务端获取视频'}
                              className="px-2 py-1 rounded-md bg-[#007AFF]/10 text-[#007AFF] hover:bg-[#007AFF]/15 disabled:opacity-40 text-[11px] font-medium inline-flex items-center gap-1 transition-colors"
                            >
                              <Download className="w-3 h-3" />
                              <span>下载</span>
                            </button>
                            <button
                              onClick={() => handleRetryTask(task)}
                              disabled={scenario === 'offline'}
                              title={scenario === 'offline' ? '需要网络' : '重新发布生成（会再次扣点）'}
                              className="px-2 py-1 rounded-md hover:bg-black/[0.05] text-[#515154] disabled:opacity-40 text-[11px] inline-flex items-center gap-1 transition-colors"
                            >
                              <RotateCcw className="w-3 h-3" />
                              <span>重试</span>
                            </button>
                            <button
                              onClick={() => handleMarkLost(task.id)}
                              className="px-2 py-1 rounded-md hover:bg-black/[0.05] text-[#86868B] text-[11px] transition-colors"
                            >
                              标记丢失
                            </button>
                          </>
                        )}

                        {['failed', 'no_artifact', 'expired', 'unresolved'].includes(task.status) && !isMissingVideo && (
                          <button
                            onClick={() => handleRetryTask(task)}
                            disabled={scenario === 'offline'}
                            title={scenario === 'offline' ? '需要网络' : '重新发布（会再次扣点）'}
                            className="px-2 py-1 rounded-md bg-amber-500/10 text-amber-700 hover:bg-amber-500/15 disabled:opacity-40 text-[11px] font-medium inline-flex items-center gap-1 transition-colors"
                          >
                            <RotateCcw className="w-3 h-3" />
                            <span>重试</span>
                          </button>
                        )}

                        <button
                          onClick={() => loadTaskIntoComposer(task)}
                          className="px-2 py-1 rounded-md hover:bg-black/[0.05] text-[#515154] text-[11px] inline-flex items-center gap-1 transition-colors"
                          title="将参数和提示词载入右侧编辑区"
                        >
                          <Edit3 className="w-3 h-3" />
                          <span>载入编辑区</span>
                        </button>
                      </div>

                      {/* Delete Button (Disabled with tooltip when holdsSlot is true per PRD §12) */}
                      <button
                        onClick={() => {
                          if (statusInfo.holdsSlot) return;
                          setTasks((prev) => prev.filter((item) => item.id !== task.id));
                          pushToast(`已删除记录 ${task.id}（本地已下载文件保留）`, 'info');
                        }}
                        disabled={statusInfo.holdsSlot}
                        title={
                          statusInfo.holdsSlot
                            ? `上游还在跑，等它结束再删（已持续 ${formatDurationTimer(task.elapsedSec || 0)}）`
                            : '删除记录（保留输出目录文件）'
                        }
                        className={`p-1.5 rounded-md transition-colors ${
                          statusInfo.holdsSlot
                            ? 'text-[#C7C7CC] cursor-not-allowed'
                            : 'text-[#86868B] hover:text-red-600 hover:bg-red-50'
                        }`}
                      >
                        <Trash2 className="w-3.5 h-3.5" />
                      </button>
                    </div>
                  </div>
                );
              })
            )}
          </div>
        </aside>

        {/* HORIZONTAL DRAGGABLE SPLITTER */}
        <div
          onMouseDown={() => {
            isDraggingH.current = true;
            document.body.style.cursor = 'col-resize';
            document.body.style.userSelect = 'none';
          }}
          className="w-1 hover:w-1.5 bg-transparent hover:bg-[#007AFF]/40 active:bg-[#007AFF] cursor-col-resize transition-all z-20 -ml-0.5"
          title="拖拽调整左栏宽度 (280–600px)"
        />

        {/* -------------------------------------------------------------------
            RIGHT WORKSPACE: Top (Composer / 编辑区) + Bottom (Drafts / 待发)
        -------------------------------------------------------------------- */}
        <main ref={workspaceRef} className="flex-1 flex flex-col overflow-hidden bg-white">
          
          {/* =================================================================
              TOP-RIGHT: 编辑区 (COMPOSER / EDITOR)
          ================================================================== */}
          <section
            style={{ height: `${editorSplitRatio * 100}%` }}
            className="flex flex-col overflow-hidden relative bg-white"
          >
            {/* Onboarding Overlay: No API Key (PRD §第一次打开 一) */}
            {scenario === 'no_key' && (
              <div className="absolute inset-0 bg-white/85 backdrop-blur-md z-20 flex flex-col items-center justify-center p-6 text-center">
                <div className="max-w-sm bg-white rounded-2xl p-6 shadow-xl border border-black/[0.08]">
                  <div className="w-11 h-11 rounded-2xl bg-gradient-to-br from-[#007AFF] to-[#5856D6] text-white flex items-center justify-center mx-auto mb-3 shadow-md">
                    <Sparkles className="w-5 h-5" />
                  </div>
                  <h3 className="text-[16px] font-semibold text-[#1D1D1F]">欢迎使用 link-video</h3>
                  <p className="text-[12.5px] text-[#6E6E73] mt-2 leading-relaxed">
                    要生成视频，需要先填一个 Linkfox API Key。在 linkfox 后台的「API 密钥」页面可以拿到。
                  </p>
                  <div className="mt-5 flex items-center justify-center gap-2.5">
                    <button
                      onClick={() => { setFocusApiKey(true); setActiveModal('settings'); }}
                      className="px-4 py-2 rounded-xl bg-[#007AFF] hover:bg-[#0066D6] text-white text-[13px] font-medium shadow-sm transition-all"
                    >
                      填入 API Key
                    </button>
                    <button
                      onClick={handleTryExample}
                      className="px-4 py-2 rounded-xl bg-[#F5F5F7] hover:bg-[#E8E8ED] text-[#1D1D1F] text-[13px] font-medium transition-all"
                    >
                      先看示例
                    </button>
                  </div>
                </div>
              </div>
            )}

            {/* Onboarding Overlay: Catalog Fetch Failed (PRD §第一次打开 二) */}
            {scenario === 'catalog_failed' && (
              <div className="absolute inset-0 bg-white/90 backdrop-blur-md z-20 flex flex-col items-center justify-center p-6 text-center">
                <div className="max-w-md bg-white rounded-2xl p-6 shadow-xl border border-amber-200/80">
                  <div className="w-10 h-10 rounded-full bg-amber-100 text-amber-600 flex items-center justify-center mx-auto mb-3">
                    <AlertTriangle className="w-5 h-5" />
                  </div>
                  <h3 className="text-[15px] font-semibold text-[#1D1D1F]">拉不到模型目录</h3>
                  <ul className="mt-2.5 text-[12px] text-[#6E6E73] space-y-1">
                    <li>· 网络不通或代理异常</li>
                    <li>· API Key 无效或已过期</li>
                    <li>· linkfox 服务临时故障</li>
                  </ul>
                  <p className="mt-3 text-[11.5px] text-[#86868B]">
                    没有目录就不知道每个模型能做什么，所以现在不能发布。左侧历史任务不受影响，仍然可以看和播。
                  </p>
                  <div className="mt-4 flex items-center justify-center gap-2.5">
                    <button
                      onClick={() => { setScenario('normal'); pushToast('模型目录刷新成功（4 个模型可用）', 'success'); }}
                      className="px-4 py-1.5 rounded-xl bg-[#007AFF] hover:bg-[#0066D6] text-white text-[12.5px] font-medium inline-flex items-center gap-1.5"
                    >
                      <RefreshCw className="w-3.5 h-3.5" />
                      <span>重试</span>
                    </button>
                    <button
                      onClick={() => { setFocusApiKey(true); setActiveModal('settings'); }}
                      className="px-4 py-1.5 rounded-xl bg-[#F5F5F7] hover:bg-[#E8E8ED] text-[#1D1D1F] text-[12.5px] font-medium"
                    >
                      检查 API Key
                    </button>
                  </div>
                </div>
              </div>
            )}

            {/* Edit Mode Banner (When double-clicking a draft item per PRD §7) */}
            {editingDraftId && (
              <div className="bg-[#007AFF]/[0.08] border-b border-[#007AFF]/20 px-4 py-1.5 flex items-center justify-between text-[12px]">
                <div className="flex items-center gap-2 text-[#007AFF] font-medium">
                  <Edit3 className="w-3.5 h-3.5" />
                  <span>
                    正在修改待发第 {drafts.findIndex((d) => d.id === editingDraftId) + 1} 条（短码 {editingDraftId}）
                  </span>
                </div>
                <button
                  onClick={() => exitEditMode(true)}
                  className="text-[#6E6E73] hover:text-[#1D1D1F] text-[11.5px]"
                >
                  退出修改模式
                </button>
              </div>
            )}

            {/* Composer Toolbar */}
            <div className="px-4 pt-3 pb-2 flex items-center justify-between">
              <div className="flex items-center gap-2">
                <span className="text-[12px] font-medium text-[#6E6E73]">
                  参考素材槽
                </span>
                <span className="text-[11.5px] text-[#86868B] tabular-nums">
                  ({editorImages.length} / {currentModelObj.maxImages} 张 · {formatBytes(editorImages.reduce((s, a) => s + a.sizeBytes, 0))} / 150 MB)
                </span>
              </div>

              <div className="flex items-center gap-1.5 relative">
                <button
                  onClick={() => setActiveModal('library')}
                  className="px-2.5 py-1 rounded-lg bg-[#F5F5F7] hover:bg-[#EAEAEF] text-[#1D1D1F] text-[12px] font-medium inline-flex items-center gap-1.5 transition-colors"
                >
                  <ImageIcon className="w-3.5 h-3.5 text-[#007AFF]" />
                  <span>从素材库选取</span>
                </button>
                <button
                  onClick={() => { setPresetMode('list'); setActiveModal('presets'); }}
                  className="px-2.5 py-1 rounded-lg bg-[#F5F5F7] hover:bg-[#EAEAEF] text-[#1D1D1F] text-[12px] font-medium inline-flex items-center gap-1.5 transition-colors"
                >
                  <Bookmark className="w-3.5 h-3.5 text-[#5856D6]" />
                  <span>套用预设</span>
                </button>

                <div className="relative">
                  <button
                    onClick={() => setShowEditorMore((v) => !v)}
                    className="p-1.5 rounded-lg hover:bg-black/[0.05] text-[#6E6E73]"
                    title="更多编辑区操作"
                  >
                    <MoreHorizontal className="w-4 h-4" />
                  </button>
                  {showEditorMore && (
                    <div className="absolute right-0 mt-1 w-44 bg-white/95 backdrop-blur-xl rounded-xl shadow-xl border border-black/[0.08] py-1 z-40 text-[12px]">
                      <button
                        onClick={() => {
                          setShowEditorMore(false);
                          if (!editorPrompt.trim()) {
                            pushToast('提示词为空，无法存为预设', 'error');
                            return;
                          }
                          setPresetFormName('');
                          setPresetFormText(editorPrompt);
                          setPresetFormAssets([...editorImages]);
                          setEditingPreset(null);
                          setPresetMode('edit');
                          setActiveModal('presets');
                        }}
                        className="w-full px-3 py-1.5 text-left hover:bg-[#007AFF] hover:text-white flex items-center gap-2"
                      >
                        <Bookmark className="w-3.5 h-3.5" />
                        <span>将当前内容存为预设</span>
                      </button>
                      <button
                        onClick={() => {
                          setShowEditorMore(false);
                          setEditorModel(config.defaultModel);
                          setEditorResolution(config.defaultResolution);
                          setEditorRatio(config.defaultRatio);
                          setEditorDuration(config.defaultDuration);
                          setEditorVoice(false);
                          setModelAdaptNotice(null);
                          pushToast('已重置为设置中的默认参数', 'info');
                        }}
                        className="w-full px-3 py-1.5 text-left hover:bg-[#007AFF] hover:text-white flex items-center gap-2"
                      >
                        <RotateCcw className="w-3.5 h-3.5" />
                        <span>重置为默认参数</span>
                      </button>
                    </div>
                  )}
                </div>
              </div>
            </div>

            {/* Unified Media Slot Strip (Draggable & Reorderable + [img=N] quick insert) */}
            <div className="px-4 pb-2.5">
              <div className="flex items-center gap-2.5 overflow-x-auto py-1">
                {editorImages.map((img, idx) => (
                  <div
                    key={img.uid || `${img.id}_${idx}`}
                    draggable
                    onDragStart={() => setDraggedImgIdx(idx)}
                    onDragOver={(e) => e.preventDefault()}
                    onDrop={() => handleImageDrop(idx)}
                    className="group relative w-16 h-16 rounded-xl border border-black/[0.1] bg-[#F5F5F7] shrink-0 overflow-hidden shadow-xs cursor-grab active:cursor-grabbing"
                  >
                    <img
                      src={img.url}
                      alt={img.name}
                      onClick={() => setPreviewImage(img)}
                      className="w-full h-full object-cover"
                    />
                    {/* Index Badge — clicking inserts [img=N] into prompt */}
                    <button
                      onClick={() => insertImgChip(idx + 1)}
                      title={`点击在提示词中插入 [img=${idx + 1}]`}
                      className="absolute bottom-1 left-1 px-1.5 py-0.2 rounded bg-black/70 hover:bg-[#007AFF] text-white text-[10px] font-medium tabular-nums transition-colors"
                    >
                      图{idx + 1}
                    </button>
                    {/* Remove Image Button */}
                    <button
                      onClick={(e) => { e.stopPropagation(); handleRemoveEditorImage(idx); }}
                      title="移除此图（后续 [img=N] 编号自动重排）"
                      className="absolute top-1 right-1 w-4 h-4 rounded-full bg-black/65 hover:bg-red-500 text-white flex items-center justify-center opacity-0 group-hover:opacity-100 transition-opacity"
                    >
                      <X className="w-2.5 h-2.5" />
                    </button>
                  </div>
                ))}

                {/* Add Image Button (+) */}
                {editorImages.length < currentModelObj.maxImages && (
                  <button
                    onClick={() => {
                      const nextSample = SAMPLE_ASSETS[editorImages.length % SAMPLE_ASSETS.length];
                      handleAddImageToSlot(nextSample);
                    }}
                    title="添加图片（或从素材库选取）"
                    className="w-16 h-16 rounded-xl border border-dashed border-black/[0.18] hover:border-[#007AFF] hover:bg-[#007AFF]/[0.04] text-[#86868B] hover:text-[#007AFF] shrink-0 flex flex-col items-center justify-center gap-1 transition-all"
                  >
                    <Plus className="w-4 h-4" />
                    <span className="text-[10px]">添加图片</span>
                  </button>
                )}
              </div>
            </div>

            {/* Prompt Textarea + Live Chip Preview */}
            <div className="flex-1 px-4 flex flex-col min-h-0">
              <div className="flex-1 flex flex-col rounded-xl border border-black/[0.1] focus-within:border-[#007AFF] focus-within:ring-3 focus-within:ring-[#007AFF]/12 bg-[#FAFAFC] focus-within:bg-white transition-all overflow-hidden">
                <textarea
                  value={editorPrompt}
                  onChange={(e) => {
                    setEditorPrompt(e.target.value);
                    if (validationErrors.length) setValidationErrors([]);
                  }}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter' && !e.shiftKey) {
                      e.preventDefault();
                      handleEnqueueOrSave();
                    }
                  }}
                  placeholder="描述镜头运动、光影与画面细节… 输入 [img=1] 引用第 1 张图（Enter 加入待发，Shift+Enter 换行）"
                  className="flex-1 w-full p-3 bg-transparent text-[13.5px] leading-relaxed text-[#1D1D1F] placeholder-[#98989D] resize-none focus:outline-none"
                />

                {/* Interactive Chip Bar at bottom of textarea */}
                <div className="px-3 py-1.5 bg-black/[0.02] border-t border-black/[0.05] flex items-center justify-between gap-2 text-[11px]">
                  <div className="flex items-center gap-1.5 flex-wrap min-w-0">
                    <span className="text-[#86868B] shrink-0">引用：</span>
                    {editorImages.length === 0 ? (
                      <span className="text-[#AEAEB2]">先添加参考图即可插入 [img=1]</span>
                    ) : (
                      editorImages.map((_, i) => (
                        <button
                          key={i}
                          onClick={() => insertImgChip(i + 1)}
                          className="px-1.5 py-0.5 rounded bg-blue-500/10 hover:bg-blue-500/20 text-blue-600 font-medium tabular-nums transition-colors"
                        >
                          + [img={i + 1}]
                        </button>
                      ))
                    )}
                    {promptImgRefs.some((r) => !r.valid) && (
                      <span className="text-red-600 font-medium ml-1">
                        存在越界引用（请删改红色编号）
                      </span>
                    )}
                  </div>
                  <span className="text-[#86868B] shrink-0 tabular-nums">
                    {editorPrompt.trim().length} 字
                  </span>
                </div>
              </div>
            </div>

            {/* Model Auto-Adaptation Notice or Multi-Item Validation Errors */}
            {modelAdaptNotice && (
              <div className="mx-4 mt-2 px-3 py-1.5 rounded-lg bg-blue-50 border border-blue-200/70 text-[11.5px] text-blue-700 flex items-center justify-between">
                <span>{modelAdaptNotice}</span>
                <button onClick={() => setModelAdaptNotice(null)} className="text-blue-500 hover:text-blue-800">
                  <X className="w-3.5 h-3.5" />
                </button>
              </div>
            )}

            {validationErrors.length > 0 && (
              <div className="mx-4 mt-2 p-2.5 rounded-xl bg-red-50 border border-red-200/80 text-[11.5px] text-red-700">
                <div className="font-semibold flex items-center justify-between">
                  <span>这条还差 {validationErrors.length} 项，没进待发：</span>
                  <button onClick={() => setValidationErrors([])} className="text-red-500 hover:text-red-800">
                    <X className="w-3.5 h-3.5" />
                  </button>
                </div>
                <ul className="mt-1 space-y-0.5 list-disc list-inside">
                  {validationErrors.map((err, i) => (
                    <li key={i}>{err}</li>
                  ))}
                </ul>
              </div>
            )}

            {/* Parameter Bar + Primary Enqueue CTA */}
            <div className="px-4 py-3 flex items-center justify-between gap-3 flex-wrap">
              <div className="flex items-center gap-2 flex-wrap">
                {/* Model Selector */}
                <select
                  value={editorModel}
                  onChange={(e) => handleModelChange(e.target.value)}
                  className="px-2.5 py-1.5 rounded-lg bg-[#F5F5F7] hover:bg-[#EAEAEF] border border-black/[0.08] text-[12.5px] font-medium text-[#1D1D1F] focus:outline-none focus:border-[#007AFF] cursor-pointer"
                >
                  {MODELS.map((m) => (
                    <option key={m.code} value={m.code}>
                      {m.name}
                    </option>
                  ))}
                </select>

                {/* Resolution Selector */}
                <select
                  value={editorResolution}
                  onChange={(e) => setEditorResolution(e.target.value)}
                  className="px-2.5 py-1.5 rounded-lg bg-[#F5F5F7] hover:bg-[#EAEAEF] border border-black/[0.08] text-[12.5px] font-medium text-[#1D1D1F] tabular-nums focus:outline-none focus:border-[#007AFF] cursor-pointer"
                >
                  {currentModelObj.resolutions.map((res) => (
                    <option key={res} value={res}>{res}</option>
                  ))}
                </select>

                {/* Aspect Ratio Selector */}
                <select
                  value={editorRatio}
                  onChange={(e) => setEditorRatio(e.target.value)}
                  className="px-2.5 py-1.5 rounded-lg bg-[#F5F5F7] hover:bg-[#EAEAEF] border border-black/[0.08] text-[12.5px] font-medium text-[#1D1D1F] tabular-nums focus:outline-none focus:border-[#007AFF] cursor-pointer"
                >
                  {currentModelObj.ratios.map((rat) => (
                    <option key={rat} value={rat}>{rat}</option>
                  ))}
                </select>

                {/* Duration Selector */}
                <select
                  value={editorDuration}
                  onChange={(e) => setEditorDuration(Number(e.target.value))}
                  className="px-2.5 py-1.5 rounded-lg bg-[#F5F5F7] hover:bg-[#EAEAEF] border border-black/[0.08] text-[12.5px] font-medium text-[#1D1D1F] tabular-nums focus:outline-none focus:border-[#007AFF] cursor-pointer"
                >
                  {currentModelObj.durations.map((dur) => (
                    <option key={dur} value={dur}>{dur}s</option>
                  ))}
                </select>

                {/* Voice Toggle (Shown only when model supports voice per PRD §3) */}
                {currentModelObj.hasVoice && (
                  <button
                    onClick={() => setEditorVoice((v) => !v)}
                    className={`px-2.5 py-1.5 rounded-lg border text-[12px] font-medium inline-flex items-center gap-1.5 transition-all ${
                      editorVoice
                        ? 'bg-[#007AFF]/10 border-[#007AFF]/30 text-[#007AFF]'
                        : 'bg-[#F5F5F7] border-black/[0.08] text-[#6E6E73] hover:text-[#1D1D1F]'
                    }`}
                  >
                    {editorVoice ? <Volume2 className="w-3.5 h-3.5" /> : <VolumeX className="w-3.5 h-3.5" />}
                    <span>语音</span>
                  </button>
                )}
              </div>

              {/* Unit Price + Action Buttons */}
              <div className="flex items-center gap-3 ml-auto">
                <div className="text-[12.5px] text-[#6E6E73] tabular-nums">
                  单价{' '}
                  {currentUnitCost != null ? (
                    <span className="font-semibold text-[#1D1D1F]">{currentUnitCost} 点</span>
                  ) : (
                    <span className="font-semibold text-red-600">未知</span>
                  )}
                </div>

                {editingDraftId ? (
                  <div className="flex items-center gap-2">
                    <button
                      onClick={() => exitEditMode(true)}
                      className="px-3 py-1.5 rounded-xl bg-[#F5F5F7] hover:bg-[#E5E5EA] text-[#1D1D1F] text-[12.5px] font-medium transition-colors"
                    >
                      取消
                    </button>
                    <button
                      onClick={handleEnqueueOrSave}
                      className="px-4 py-1.5 rounded-xl bg-[#007AFF] hover:bg-[#0066D6] active:scale-[0.98] text-white text-[12.5px] font-medium shadow-sm transition-all"
                    >
                      保存修改
                    </button>
                  </div>
                ) : (
                  <button
                    onClick={handleEnqueueOrSave}
                    className="px-4 py-1.5 rounded-xl bg-[#1D1D1F] hover:bg-[#333336] active:scale-[0.98] text-white text-[12.5px] font-medium shadow-sm inline-flex items-center gap-1.5 transition-all"
                  >
                    <Plus className="w-3.5 h-3.5" />
                    <span>加入待发</span>
                  </button>
                )}
              </div>
            </div>
          </section>

          {/* VERTICAL DRAGGABLE SPLITTER */}
          <div
            onMouseDown={() => {
              isDraggingV.current = true;
              document.body.style.cursor = 'row-resize';
              document.body.style.userSelect = 'none';
            }}
            className="h-1.5 bg-[#F2F2F4] hover:bg-[#007AFF]/35 active:bg-[#007AFF] border-y border-black/[0.07] cursor-row-resize transition-colors shrink-0 flex items-center justify-center"
            title="拖拽调整编辑区与待发区比例"
          >
            <div className="w-8 h-0.5 rounded-full bg-black/20" />
          </div>

          {/* =================================================================
              BOTTOM-RIGHT: 待发区 (DRAFTS QUEUE)
          ================================================================== */}
          <section
            style={{ height: `${(1 - editorSplitRatio) * 100}%` }}
            onDragOver={(e) => { e.preventDefault(); setIsDraftDragOver(true); }}
            onDragLeave={() => setIsDraftDragOver(false)}
            onDrop={(e) => {
              e.preventDefault();
              setIsDraftDragOver(false);
              if (e.dataTransfer.files?.length > 0) {
                handleImportSampleJsonl();
              }
            }}
            className={`flex flex-col overflow-hidden bg-[#FAFAFC] transition-colors ${
              isDraftDragOver ? 'ring-2 ring-inset ring-[#007AFF] bg-[#007AFF]/[0.03]' : ''
            }`}
          >
            {/* Drafts Header / Batch Action Bar */}
            <div className="px-4 py-2.5 bg-white/80 backdrop-blur-md border-b border-black/[0.06] flex items-center justify-between gap-2 shrink-0">
              {selectedDraftIds.length > 0 ? (
                <div className="flex items-center justify-between w-full">
                  <div className="flex items-center gap-2.5 text-[12.5px]">
                    <span className="font-semibold text-[#007AFF] tabular-nums">
                      已选 {selectedDraftIds.length} 条
                    </span>
                    <button
                      onClick={() => setActiveModal('batch_edit')}
                      className="px-2.5 py-1 rounded-lg bg-[#007AFF]/10 hover:bg-[#007AFF]/15 text-[#007AFF] text-[12px] font-medium transition-colors"
                    >
                      批量改参数
                    </button>
                    <button
                      onClick={() => {
                        setDrafts((prev) => prev.filter((d) => !selectedDraftIds.includes(d.id)));
                        setSelectedDraftIds([]);
                        pushToast(`已从待发移除 ${selectedDraftIds.length} 条`, 'info');
                      }}
                      className="px-2.5 py-1 rounded-lg bg-red-50 hover:bg-red-100 text-red-600 text-[12px] font-medium transition-colors"
                    >
                      删除
                    </button>
                  </div>
                  <button
                    onClick={() => setSelectedDraftIds([])}
                    className="text-[12px] text-[#6E6E73] hover:text-[#1D1D1F]"
                  >
                    取消选择
                  </button>
                </div>
              ) : (
                <>
                  <div className="flex items-center gap-2 text-[13px] tabular-nums">
                    <span className="font-semibold text-[#1D1D1F]">
                      待发 {draftSummary.count} 条
                    </span>
                    <span className="text-[#86868B]">·</span>
                    {draftSummary.unknownCount > 0 ? (
                      <span className="text-red-600 font-medium">
                        {draftSummary.unknownCount} 条无法报价
                      </span>
                    ) : (
                      <span className="text-[#515154]">
                        预估 <strong className="font-semibold text-[#1D1D1F]">{draftSummary.totalPoints} 点</strong>
                      </span>
                    )}
                  </div>

                  <div className="flex items-center gap-1.5">
                    <button
                      onClick={handleImportSampleJsonl}
                      title="导入 prompts.jsonl 或 queue.jsonl（支持直接拖入待发区）"
                      className="px-2.5 py-1 rounded-lg bg-[#F5F5F7] hover:bg-[#EAEAEF] text-[#1D1D1F] text-[12px] font-medium inline-flex items-center gap-1 transition-colors"
                    >
                      <Upload className="w-3 h-3 text-[#6E6E73]" />
                      <span>导入</span>
                    </button>
                    <button
                      onClick={handleExportJsonl}
                      disabled={drafts.length === 0}
                      className="px-2.5 py-1 rounded-lg bg-[#F5F5F7] hover:bg-[#EAEAEF] disabled:opacity-40 text-[#1D1D1F] text-[12px] font-medium inline-flex items-center gap-1 transition-colors"
                    >
                      <Download className="w-3 h-3 text-[#6E6E73]" />
                      <span>导出</span>
                    </button>
                    <button
                      onClick={() => {
                        if (drafts.length === 0) return;
                        setDrafts([]);
                        setSelectedDraftIds([]);
                        if (editingDraftId) exitEditMode(true);
                        pushToast('已清空待发队列', 'info');
                      }}
                      disabled={drafts.length === 0}
                      className="px-2.5 py-1 rounded-lg hover:bg-red-50 disabled:opacity-40 text-[#6E6E73] hover:text-red-600 text-[12px] font-medium transition-colors"
                    >
                      清空
                    </button>

                    <div className="h-4 w-[1px] bg-black/[0.08] mx-0.5" />

                    <button
                      onClick={() => {
                        if (drafts.length === 0 || draftSummary.unknownCount > 0) return;
                        if (scenario === 'offline') {
                          pushToast('当前离线，不能发布。恢复网络后重试', 'error');
                          return;
                        }
                        if (config.confirmBeforePublish) {
                          setActiveModal('publish_confirm');
                        } else {
                          handlePublishConfirm();
                        }
                      }}
                      disabled={drafts.length === 0 || draftSummary.unknownCount > 0 || scenario === 'no_key' || scenario === 'catalog_failed'}
                      title={
                        scenario === 'offline'
                          ? '当前离线，不能发布'
                          : draftSummary.unknownCount > 0
                          ? '存在无法报价的条目，不能发布'
                          : '发布后开始扣点并进入任务中心自动生成'
                      }
                      className="px-3.5 py-1 rounded-lg bg-[#007AFF] hover:bg-[#0066D6] disabled:bg-black/15 disabled:text-black/35 active:scale-[0.98] text-white text-[12.5px] font-medium shadow-xs inline-flex items-center gap-1.5 transition-all"
                    >
                      <Sparkles className="w-3.5 h-3.5" />
                      <span>发布</span>
                    </button>
                  </div>
                </>
              )}
            </div>

            {/* Drafts List */}
            <div className="flex-1 overflow-y-auto p-3 space-y-2">
              {drafts.length === 0 ? (
                <div className="h-full flex flex-col items-center justify-center text-center px-6 py-8">
                  <p className="text-[12.5px] font-medium text-[#515154]">待发为空</p>
                  <p className="text-[11.5px] text-[#86868B] mt-1">
                    在上方填好一条，点「加入待发」，或将 <code className="bg-black/[0.04] px-1 rounded">.jsonl</code> 文件拖入此处
                  </p>
                </div>
              ) : (
                drafts.map((draft, idx) => {
                  const modelObj = MODELS.find((m) => m.code === draft.model);
                  const cost = calcPrice(draft.model, draft.resolution, draft.duration);
                  const isChecked = selectedDraftIds.includes(draft.id);
                  const isEditingThis = editingDraftId === draft.id;
                  const isExpanded = expandedDraftId === draft.id;

                  return (
                    <div
                      key={draft.id}
                      draggable
                      onDragStart={() => setDraggedDraftIdx(idx)}
                      onDragOver={(e) => e.preventDefault()}
                      onDrop={() => {
                        if (draggedDraftIdx === null || draggedDraftIdx === idx) return;
                        setDrafts((prev) => {
                          const next = [...prev];
                          const [moved] = next.splice(draggedDraftIdx, 1);
                          next.splice(idx, 0, moved);
                          return next;
                        });
                        setDraggedDraftIdx(null);
                      }}
                      onClick={() => setExpandedDraftId(isExpanded ? null : draft.id)}
                      onDoubleClick={() => loadDraftIntoEditMode(draft)}
                      className={`group rounded-xl p-2.5 border transition-all cursor-pointer ${
                        isEditingThis
                          ? 'bg-[#007AFF]/[0.05] border-[#007AFF] shadow-xs'
                          : isChecked
                          ? 'bg-blue-50/60 border-blue-300/80'
                          : 'bg-white border-black/[0.07] hover:border-black/[0.15] shadow-[0_1px_2px_rgba(0,0,0,0.02)]'
                      }`}
                    >
                      <div className="flex items-center gap-2.5">
                        {/* Selection Checkbox */}
                        <input
                          type="checkbox"
                          checked={isChecked}
                          onClick={(e) => e.stopPropagation()}
                          onChange={(e) => {
                            if (e.target.checked) {
                              setSelectedDraftIds((prev) => [...prev, draft.id]);
                            } else {
                              setSelectedDraftIds((prev) => prev.filter((id) => id !== draft.id));
                            }
                          }}
                          className="w-3.5 h-3.5 rounded border-black/25 text-[#007AFF] focus:ring-0 cursor-pointer shrink-0"
                        />

                        {/* Cover Thumbnail + (+N) extra badge */}
                        <div
                          onClick={(e) => {
                            e.stopPropagation();
                            if (draft.images?.[0]) setPreviewImage(draft.images[0]);
                          }}
                          className="w-11 h-11 rounded-lg bg-[#F5F5F7] border border-black/[0.08] shrink-0 overflow-hidden relative"
                        >
                          {draft.images?.[0] ? (
                            <img src={draft.images[0].url} alt="" className="w-full h-full object-cover" />
                          ) : (
                            <ImageIcon className="w-4 h-4 text-[#86868B] m-auto mt-3.5" />
                          )}
                          {draft.images?.length > 1 && (
                            <span className="absolute bottom-0.5 right-0.5 px-1 rounded bg-black/70 text-white text-[9.5px] font-medium tabular-nums">
                              +{draft.images.length - 1}
                            </span>
                          )}
                        </div>

                        {/* Prompt & Spec Line */}
                        <div className="flex-1 min-w-0">
                          <div className="flex items-center gap-1.5">
                            <span className="text-[10.5px] font-mono text-[#86868B] tabular-nums">#{idx + 1}</span>
                            <p className="text-[12.5px] text-[#1D1D1F] truncate font-medium" title={draft.prompt}>
                              {renderPromptWithChips(draft.prompt, draft.images?.length || 0)}
                            </p>
                          </div>
                          <div className="mt-1 flex items-center flex-wrap gap-x-1.5 text-[11px] text-[#86868B] tabular-nums">
                            <span className="text-[#515154]">{modelObj?.name || draft.model}</span>
                            <span>·</span>
                            <span>{draft.resolution}</span>
                            <span>·</span>
                            <span>{draft.ratio}</span>
                            <span>·</span>
                            <span>{draft.duration}s</span>
                            {draft.voice && (
                              <>
                                <span>·</span>
                                <span className="text-[#007AFF]">语音</span>
                              </>
                            )}
                            <span>·</span>
                            {cost != null ? (
                              <span className="font-medium text-[#1D1D1F]">{cost} 点</span>
                            ) : (
                              <span className="font-medium text-red-600">价格未知</span>
                            )}
                          </div>
                        </div>

                        {/* Hover Quick Actions */}
                        <div
                          onClick={(e) => e.stopPropagation()}
                          className="flex items-center gap-0.5 opacity-0 group-hover:opacity-100 transition-opacity shrink-0"
                        >
                          <button
                            onClick={() => loadDraftIntoEditMode(draft)}
                            title="载入编辑区修改（或直接双击条目）"
                            className="p-1.5 rounded-lg hover:bg-black/[0.06] text-[#515154] hover:text-[#007AFF]"
                          >
                            <Edit3 className="w-3.5 h-3.5" />
                          </button>
                          <button
                            onClick={() => {
                              setDrafts((prev) => {
                                const next = [...prev];
                                const [item] = next.splice(idx, 1);
                                next.unshift(item);
                                return next;
                              });
                              pushToast('已置顶到待发队首', 'info');
                            }}
                            title="置顶到队首"
                            className="p-1.5 rounded-lg hover:bg-black/[0.06] text-[#515154]"
                          >
                            <ArrowUpToLine className="w-3.5 h-3.5" />
                          </button>
                          <button
                            onClick={() => {
                              const copy = { ...draft, id: randomHex8() };
                              setDrafts((prev) => {
                                const next = [...prev];
                                next.splice(idx + 1, 0, copy);
                                return next;
                              });
                              pushToast('已复制一条到下方', 'info');
                            }}
                            title="复制一条"
                            className="p-1.5 rounded-lg hover:bg-black/[0.06] text-[#515154]"
                          >
                            <Copy className="w-3.5 h-3.5" />
                          </button>
                          <button
                            onClick={() => {
                              setDrafts((prev) => prev.filter((d) => d.id !== draft.id));
                              if (editingDraftId === draft.id) exitEditMode(true);
                            }}
                            title="移出待发"
                            className="p-1.5 rounded-lg hover:bg-red-50 text-[#86868B] hover:text-red-600"
                          >
                            <Trash2 className="w-3.5 h-3.5" />
                          </button>
                        </div>
                      </div>

                      {/* Expanded Single-Click Detail Drawer */}
                      {isExpanded && (
                        <div className="mt-2.5 pt-2.5 border-t border-black/[0.06] text-[11.5px] text-[#515154] space-y-2">
                          <p className="leading-relaxed bg-[#F5F5F7] p-2 rounded-lg select-text">
                            {draft.prompt}
                          </p>
                          <div className="flex items-center gap-2 overflow-x-auto">
                            {draft.images.map((im, i) => (
                              <div key={i} className="flex items-center gap-1.5 bg-white border border-black/[0.08] rounded-md px-2 py-1 shrink-0">
                                <img src={im.url} alt="" className="w-5 h-5 rounded object-cover" />
                                <span>[img={i + 1}] {im.name}</span>
                              </div>
                            ))}
                          </div>
                        </div>
                      )}
                    </div>
                  );
                })
              )}
            </div>
          </section>
        </main>
      </div>

      {/* =====================================================================
          APPLE SHEET MODALS & LIGHTBOXES
      ====================================================================== */}

      {/* 1. Publish Confirmation Sheet (PRD §8) */}
      {activeModal === 'publish_confirm' && (
        <div className="fixed inset-0 bg-black/30 backdrop-blur-xs z-50 flex items-center justify-center p-4">
          <div className="w-full max-w-sm bg-white/95 backdrop-blur-2xl rounded-2xl shadow-2xl border border-black/[0.08] p-5 text-center">
            <div className="w-11 h-11 rounded-2xl bg-[#007AFF]/10 text-[#007AFF] flex items-center justify-center mx-auto mb-3">
              <Sparkles className="w-5 h-5" />
            </div>
            <h3 className="text-[15px] font-semibold text-[#1D1D1F] tabular-nums">
              共 {draftSummary.count} 条，预估 {draftSummary.totalPoints} 点
            </h3>
            <p className="text-[12.5px] text-[#6E6E73] mt-1.5 leading-relaxed">
              这批发布后将进入任务中心自动提交生成，扣点无法撤销，确认发布？
            </p>
            <div className="mt-5 flex items-center gap-2.5">
              <button
                onClick={() => setActiveModal(null)}
                className="flex-1 py-2 rounded-xl bg-[#F5F5F7] hover:bg-[#E5E5EA] text-[#1D1D1F] text-[13px] font-medium transition-colors"
              >
                取消
              </button>
              <button
                onClick={handlePublishConfirm}
                className="flex-1 py-2 rounded-xl bg-[#007AFF] hover:bg-[#0066D6] text-white text-[13px] font-medium shadow-sm transition-colors"
              >
                确认发布
              </button>
            </div>
          </div>
        </div>
      )}

      {/* 2. Batch Edit Parameters Sheet (PRD §7) */}
      {activeModal === 'batch_edit' && (
        <div className="fixed inset-0 bg-black/30 backdrop-blur-xs z-50 flex items-center justify-center p-4">
          <div className="w-full max-w-md bg-white rounded-2xl shadow-2xl border border-black/[0.08] overflow-hidden">
            <div className="px-5 py-3.5 border-b border-black/[0.07] flex items-center justify-between">
              <h3 className="text-[14px] font-semibold text-[#1D1D1F] tabular-nums">
                批量改参数（已选 {selectedDraftIds.length} 条）
              </h3>
              <button onClick={() => setActiveModal(null)} className="text-[#86868B] hover:text-[#1D1D1F]">
                <X className="w-4 h-4" />
              </button>
            </div>
            <div className="p-5 space-y-3.5 text-[12.5px]">
              <div className="grid grid-cols-2 gap-3">
                <div>
                  <label className="block text-[#6E6E73] mb-1">目标模型</label>
                  <select
                    value={batchModel}
                    onChange={(e) => {
                      const m = MODELS.find((x) => x.code === e.target.value);
                      setBatchModel(e.target.value);
                      if (m) {
                        setBatchResolution(m.resolutions[0]);
                        setBatchRatio(m.ratios[0]);
                        setBatchDuration(m.durations[0]);
                      }
                    }}
                    className="w-full px-2.5 py-1.5 rounded-lg bg-[#F5F5F7] border border-black/[0.08]"
                  >
                    {MODELS.map((m) => (
                      <option key={m.code} value={m.code}>{m.name}</option>
                    ))}
                  </select>
                </div>
                <div>
                  <label className="block text-[#6E6E73] mb-1">分辨率</label>
                  <select
                    value={batchResolution}
                    onChange={(e) => setBatchResolution(e.target.value)}
                    className="w-full px-2.5 py-1.5 rounded-lg bg-[#F5F5F7] border border-black/[0.08]"
                  >
                    {(MODELS.find((m) => m.code === batchModel)?.resolutions || []).map((r) => (
                      <option key={r} value={r}>{r}</option>
                    ))}
                  </select>
                </div>
                <div>
                  <label className="block text-[#6E6E73] mb-1">比例</label>
                  <select
                    value={batchRatio}
                    onChange={(e) => setBatchRatio(e.target.value)}
                    className="w-full px-2.5 py-1.5 rounded-lg bg-[#F5F5F7] border border-black/[0.08]"
                  >
                    {(MODELS.find((m) => m.code === batchModel)?.ratios || []).map((r) => (
                      <option key={r} value={r}>{r}</option>
                    ))}
                  </select>
                </div>
                <div>
                  <label className="block text-[#6E6E73] mb-1">时长</label>
                  <select
                    value={batchDuration}
                    onChange={(e) => setBatchDuration(Number(e.target.value))}
                    className="w-full px-2.5 py-1.5 rounded-lg bg-[#F5F5F7] border border-black/[0.08]"
                  >
                    {(MODELS.find((m) => m.code === batchModel)?.durations || []).map((d) => (
                      <option key={d} value={d}>{d}s</option>
                    ))}
                  </select>
                </div>
              </div>
              <p className="text-[11.5px] text-[#86868B]">
                应用后将统一更新所选待发条目的模型与规格参数。
              </p>
            </div>
            <div className="px-5 py-3 bg-[#F6F6F8] border-t border-black/[0.07] flex justify-end gap-2">
              <button
                onClick={() => setActiveModal(null)}
                className="px-3.5 py-1.5 rounded-xl bg-white border border-black/[0.08] text-[12.5px] font-medium"
              >
                取消
              </button>
              <button
                onClick={() => {
                  const m = MODELS.find((x) => x.code === batchModel);
                  setDrafts((prev) =>
                    prev.map((d) =>
                      selectedDraftIds.includes(d.id)
                        ? {
                            ...d,
                            model: batchModel,
                            resolution: batchResolution,
                            ratio: batchRatio,
                            duration: batchDuration,
                            voice: m?.hasVoice ? d.voice : false,
                          }
                        : d
                    )
                  );
                  pushToast(`已批量更新 ${selectedDraftIds.length} 条待发参数`, 'success');
                  setActiveModal(null);
                }}
                className="px-4 py-1.5 rounded-xl bg-[#007AFF] text-white text-[12.5px] font-medium"
              >
                应用到选中
              </button>
            </div>
          </div>
        </div>
      )}

      {/* 3. Asset Library Modal (素材库 PRD §2) */}
      {activeModal === 'library' && (
        <div className="fixed inset-0 bg-black/30 backdrop-blur-xs z-50 flex items-center justify-center p-4">
          <div className="w-full max-w-2xl bg-white rounded-2xl shadow-2xl border border-black/[0.08] overflow-hidden flex flex-col max-h-[82vh]">
            <div className="px-5 py-3.5 border-b border-black/[0.07] flex items-center justify-between">
              <div>
                <h3 className="text-[14.5px] font-semibold text-[#1D1D1F]">素材库</h3>
                <p className="text-[11.5px] text-[#86868B]">
                  对应目录 <code className="bg-black/[0.04] px-1 rounded">data/library/</code> · 点击图片直接加入当前编辑区素材槽
                </p>
              </div>
              <div className="flex items-center gap-2">
                <button
                  onClick={() => {
                    const colors = [
                      ['#8B5CF6', '#5B21B6', '#DDD6FE', 'NEW SKU', 'bottle'],
                      ['#14B8A6', '#0F766E', '#99F6E4', 'STUDIO X', 'camera'],
                    ];
                    const pick = colors[library.length % colors.length];
                    const added = {
                      id: `lib_${Date.now()}`,
                      name: `新增参考图_${library.length + 1}.jpg`,
                      sizeBytes: 1920000,
                      url: makeSvgCover(...pick),
                    };
                    setLibrary((prev) => [added, ...prev]);
                    pushToast(`已复制 ${added.name} 进素材库`, 'success');
                  }}
                  className="px-3 py-1.5 rounded-lg bg-[#007AFF] hover:bg-[#0066D6] text-white text-[12px] font-medium inline-flex items-center gap-1"
                >
                  <Plus className="w-3.5 h-3.5" />
                  <span>导入本地图</span>
                </button>
                <button onClick={() => setActiveModal(null)} className="p-1.5 rounded-lg hover:bg-black/[0.05] text-[#6E6E73]">
                  <X className="w-4 h-4" />
                </button>
              </div>
            </div>

            <div className="p-5 overflow-y-auto grid grid-cols-3 sm:grid-cols-4 gap-3.5">
              {library.map((asset) => (
                <div
                  key={asset.id}
                  onClick={() => {
                    handleAddImageToSlot(asset);
                    pushToast(`已将「${asset.name}」加入编辑区素材槽`, 'success');
                  }}
                  className="group rounded-xl border border-black/[0.08] bg-[#FAFAFC] hover:border-[#007AFF] overflow-hidden cursor-pointer transition-all shadow-xs hover:shadow-md relative"
                >
                  <div className="aspect-square bg-[#F5F5F7] overflow-hidden">
                    <img src={asset.url} alt={asset.name} className="w-full h-full object-cover group-hover:scale-105 transition-transform duration-300" />
                  </div>
                  <div className="p-2">
                    <p className="text-[11.5px] font-medium text-[#1D1D1F] truncate">{asset.name}</p>
                    <p className="text-[10.5px] text-[#86868B] tabular-nums">{formatBytes(asset.sizeBytes)}</p>
                  </div>
                  <button
                    onClick={(e) => {
                      e.stopPropagation();
                      setLibrary((prev) => prev.filter((a) => a.id !== asset.id));
                      pushToast(`已从素材库删除 ${asset.name}`, 'info');
                    }}
                    title="从库中删除"
                    className="absolute top-1.5 right-1.5 w-6 h-6 rounded-full bg-black/60 hover:bg-red-600 text-white flex items-center justify-center opacity-0 group-hover:opacity-100 transition-opacity"
                  >
                    <Trash2 className="w-3 h-3" />
                  </button>
                </div>
              ))}
            </div>
          </div>
        </div>
      )}

      {/* 4. Presets Modal (预设 两态互斥 PRD §5) */}
      {activeModal === 'presets' && (
        <div className="fixed inset-0 bg-black/30 backdrop-blur-xs z-50 flex items-center justify-center p-4">
          <div className="w-full max-w-2xl bg-white rounded-2xl shadow-2xl border border-black/[0.08] overflow-hidden flex flex-col max-h-[82vh]">
            <div className="px-5 py-3.5 border-b border-black/[0.07] flex items-center justify-between">
              <div className="flex items-center gap-2">
                <h3 className="text-[14.5px] font-semibold text-[#1D1D1F]">
                  {presetMode === 'list' ? '提示词预设' : editingPreset ? '修改预设' : '新建预设'}
                </h3>
                <span className="text-[11.5px] text-[#86868B]">
                  {presetMode === 'list' ? '点击卡片直接填进编辑区' : '支持同时保存提示词与配套参考图'}
                </span>
              </div>
              <div className="flex items-center gap-2">
                {presetMode === 'list' ? (
                  <button
                    onClick={() => {
                      setEditingPreset(null);
                      setPresetFormName('');
                      setPresetFormText('');
                      setPresetFormAssets([]);
                      setPresetMode('edit');
                    }}
                    className="px-3 py-1.5 rounded-lg bg-[#5856D6] hover:bg-[#4745B5] text-white text-[12px] font-medium inline-flex items-center gap-1"
                  >
                    <Plus className="w-3.5 h-3.5" />
                    <span>新建预设</span>
                  </button>
                ) : (
                  <button
                    onClick={() => setPresetMode('list')}
                    className="px-3 py-1.5 rounded-lg bg-[#F5F5F7] text-[#1D1D1F] text-[12px] font-medium"
                  >
                    返回列表
                  </button>
                )}
                <button onClick={() => setActiveModal(null)} className="p-1.5 rounded-lg hover:bg-black/[0.05] text-[#6E6E73]">
                  <X className="w-4 h-4" />
                </button>
              </div>
            </div>

            {presetMode === 'list' ? (
              <div className="p-5 overflow-y-auto grid grid-cols-1 sm:grid-cols-2 gap-3.5">
                {presets.map((pre) => {
                  const displayTitle = pre.name?.trim() || pre.text.slice(0, 16);
                  return (
                    <div
                      key={pre.id}
                      onClick={() => {
                        setEditorPrompt(pre.text);
                        setEditorImages([...pre.assets]);
                        setEditingDraftId(null);
                        setValidationErrors([]);
                        setActiveModal(null);
                        pushToast(`已套用预设「${displayTitle}」`, 'success');
                      }}
                      className="group p-3.5 rounded-xl border border-black/[0.08] bg-[#FAFAFC] hover:bg-white hover:border-[#5856D6] hover:shadow-md cursor-pointer transition-all flex flex-col justify-between"
                    >
                      <div>
                        <div className="flex items-center justify-between gap-2">
                          <h4 className="text-[13px] font-semibold text-[#1D1D1F] truncate">{displayTitle}</h4>
                          <div onClick={(e) => e.stopPropagation()} className="flex items-center gap-1 opacity-0 group-hover:opacity-100 transition-opacity">
                            <button
                              onClick={() => {
                                setEditingPreset(pre);
                                setPresetFormName(pre.name || '');
                                setPresetFormText(pre.text);
                                setPresetFormAssets([...pre.assets]);
                                setPresetMode('edit');
                              }}
                              className="p-1 rounded hover:bg-black/[0.06] text-[#515154]"
                              title="编辑预设"
                            >
                              <Edit3 className="w-3.5 h-3.5" />
                            </button>
                            <button
                              onClick={() => {
                                setPresets((prev) => prev.filter((p) => p.id !== pre.id));
                                pushToast('已删除预设', 'info');
                              }}
                              className="p-1 rounded hover:bg-red-50 text-[#86868B] hover:text-red-600"
                              title="删除预设"
                            >
                              <Trash2 className="w-3.5 h-3.5" />
                            </button>
                          </div>
                        </div>
                        <p className="mt-1.5 text-[12px] text-[#515154] line-clamp-2 leading-relaxed">
                          {pre.text}
                        </p>
                      </div>

                      <div className="mt-3 pt-2 border-t border-black/[0.05] flex items-center justify-between">
                        <div className="flex items-center gap-1.5">
                          {pre.assets.map((a, i) => (
                            <img key={i} src={a.url} alt="" className="w-6 h-6 rounded object-cover border border-black/10" />
                          ))}
                          {pre.assets.length === 0 && <span className="text-[11px] text-[#86868B]">仅纯文本提示词</span>}
                        </div>
                        <span className="text-[11px] text-[#5856D6] font-medium group-hover:translate-x-0.5 transition-transform">
                          点击取用 →
                        </span>
                      </div>
                    </div>
                  );
                })}
              </div>
            ) : (
              <div className="p-5 space-y-4 text-[12.5px]">
                <div>
                  <label className="block font-medium text-[#1D1D1F] mb-1">预设名称（可留空，留空自动取正文前 16 字）</label>
                  <input
                    type="text"
                    value={presetFormName}
                    onChange={(e) => setPresetFormName(e.target.value)}
                    placeholder="例如：电商主图慢推"
                    className="w-full px-3 py-2 rounded-xl bg-[#F5F5F7] border border-black/[0.08] focus:bg-white focus:border-[#5856D6] focus:outline-none"
                  />
                </div>
                <div>
                  <label className="block font-medium text-[#1D1D1F] mb-1">提示词正文（必填）</label>
                  <textarea
                    rows={4}
                    value={presetFormText}
                    onChange={(e) => setPresetFormText(e.target.value)}
                    placeholder="输入提示词模板，可用 [img=1] 引用下方附带的第 1 张图"
                    className="w-full p-3 rounded-xl bg-[#F5F5F7] border border-black/[0.08] focus:bg-white focus:border-[#5856D6] focus:outline-none"
                  />
                </div>
                <div>
                  <label className="block font-medium text-[#1D1D1F] mb-1.5">配套参考图（{presetFormAssets.length} 张）</label>
                  <div className="flex items-center gap-2 flex-wrap">
                    {presetFormAssets.map((a, idx) => (
                      <div key={idx} className="relative w-14 h-14 rounded-lg overflow-hidden border border-black/10">
                        <img src={a.url} alt="" className="w-full h-full object-cover" />
                        <button
                          onClick={() => setPresetFormAssets((prev) => prev.filter((_, i) => i !== idx))}
                          className="absolute top-0.5 right-0.5 w-4 h-4 rounded-full bg-black/70 text-white flex items-center justify-center"
                        >
                          <X className="w-2.5 h-2.5" />
                        </button>
                      </div>
                    ))}
                    <button
                      onClick={() => setPresetFormAssets((prev) => [...prev, SAMPLE_ASSETS[prev.length % SAMPLE_ASSETS.length]])}
                      className="w-14 h-14 rounded-lg border border-dashed border-black/20 hover:border-[#5856D6] text-[#86868B] flex items-center justify-center"
                    >
                      <Plus className="w-4 h-4" />
                    </button>
                  </div>
                </div>
                <div className="pt-2 flex justify-end gap-2">
                  <button
                    onClick={() => setPresetMode('list')}
                    className="px-4 py-1.5 rounded-xl bg-[#F5F5F7] text-[#1D1D1F] font-medium"
                  >
                    取消
                  </button>
                  <button
                    onClick={() => {
                      if (!presetFormText.trim()) {
                        pushToast('预设正文不能为空', 'error');
                        return;
                      }
                      if (editingPreset) {
                        setPresets((prev) =>
                          prev.map((p) =>
                            p.id === editingPreset.id
                              ? { ...p, name: presetFormName.trim() || null, text: presetFormText.trim(), assets: presetFormAssets }
                              : p
                          )
                        );
                        pushToast('已更新预设', 'success');
                      } else {
                        setPresets((prev) => [
                          {
                            id: `pre_${Date.now()}`,
                            name: presetFormName.trim() || null,
                            text: presetFormText.trim(),
                            assets: presetFormAssets,
                          },
                          ...prev,
                        ]);
                        pushToast('已保存新预设', 'success');
                      }
                      setPresetMode('list');
                    }}
                    className="px-4 py-1.5 rounded-xl bg-[#5856D6] text-white font-medium"
                  >
                    保存预设
                  </button>
                </div>
              </div>
            )}
          </div>
        </div>
      )}

      {/* 5. Settings Modal (设置 6 组完整配置 PRD §16) */}
      {activeModal === 'settings' && (
        <div className="fixed inset-0 bg-black/30 backdrop-blur-xs z-50 flex items-center justify-center p-4">
          <div className="w-full max-w-2xl bg-white rounded-2xl shadow-2xl border border-black/[0.08] overflow-hidden flex h-[500px]">
            {/* macOS Sidebar Navigation */}
            <div className="w-44 bg-[#F6F6F8] border-r border-black/[0.07] p-3 flex flex-col justify-between">
              <div className="space-y-1">
                <p className="px-2.5 py-1 text-[11px] font-semibold text-[#86868B] uppercase tracking-wider">偏好设置</p>
                {[
                  { id: 'credentials', label: '凭据与密钥' },
                  { id: 'defaults', label: '默认参数' },
                  { id: 'output', label: '输出与命名' },
                  { id: 'queue', label: '队列与并发' },
                  { id: 'ui', label: '界面与通知' },
                  { id: 'models', label: '模型与缓存' },
                ].map((tab) => (
                  <button
                    key={tab.id}
                    onClick={() => setSettingsTab(tab.id)}
                    className={`w-full px-2.5 py-1.5 rounded-lg text-left text-[12.5px] font-medium transition-colors ${
                      settingsTab === tab.id
                        ? 'bg-[#007AFF] text-white shadow-xs'
                        : 'text-[#424245] hover:bg-black/[0.05]'
                    }`}
                  >
                    {tab.label}
                  </button>
                ))}
              </div>
              <div className="px-2.5 py-1 text-[10.5px] text-[#86868B] font-mono">
                data/config.json
              </div>
            </div>

            {/* Settings Content Area */}
            <div className="flex-1 flex flex-col overflow-hidden">
              <div className="px-5 py-3.5 border-b border-black/[0.07] flex items-center justify-between">
                <h3 className="text-[14px] font-semibold text-[#1D1D1F]">
                  {
                    {
                      credentials: '一、凭据（Linkfox API Key）',
                      defaults: '二、新建默认参数',
                      output: '三、输出目录与文件命名',
                      queue: '四、队列与并发控制',
                      ui: '五、界面交互与完成提醒',
                      models: '六、白名单模型与缩略图缓存',
                    }[settingsTab]
                  }
                </h3>
                <button onClick={() => setActiveModal(null)} className="p-1 rounded-lg hover:bg-black/[0.05] text-[#6E6E73]">
                  <X className="w-4 h-4" />
                </button>
              </div>

              <div className="flex-1 overflow-y-auto p-5 space-y-4 text-[12.5px]">
                {settingsTab === 'credentials' && (
                  <div className="space-y-3">
                    <div>
                      <label className="block font-medium text-[#1D1D1F] mb-1">Linkfox API Key</label>
                      <div className="flex gap-2">
                        <input
                          type="password"
                          autoFocus={focusApiKey}
                          value={config.apiKey}
                          onChange={(e) => setConfig({ ...config, apiKey: e.target.value })}
                          placeholder="输入 sk- 开头的密钥"
                          className="flex-1 px-3 py-2 rounded-xl bg-[#F5F5F7] border border-black/[0.08] font-mono focus:bg-white focus:border-[#007AFF] focus:outline-none"
                        />
                        <button
                          onClick={() => {
                            if (!config.apiKey.trim()) {
                              pushToast('API Key 不能为空', 'error');
                              return;
                            }
                            setScenario('normal');
                            pushToast('验证通过：成功拉取模型目录（4 个模型可用）', 'success');
                          }}
                          className="px-3.5 py-2 rounded-xl bg-[#007AFF] text-white font-medium shrink-0"
                        >
                          验证并保存
                        </button>
                      </div>
                      <p className="mt-1.5 text-[11.5px] text-[#86868B]">
                        保存时通过免费模型目录接口实时校验；密钥保存在本地工作区 <code className="bg-black/[0.04] px-1 rounded">data/.env</code> 中。
                      </p>
                    </div>
                  </div>
                )}

                {settingsTab === 'defaults' && (
                  <div className="space-y-3.5">
                    <div className="grid grid-cols-2 gap-3">
                      <div>
                        <label className="block text-[#6E6E73] mb-1">默认模型</label>
                        <select
                          value={config.defaultModel}
                          onChange={(e) => setConfig({ ...config, defaultModel: e.target.value })}
                          className="w-full px-3 py-2 rounded-xl bg-[#F5F5F7] border border-black/[0.08]"
                        >
                          {MODELS.map((m) => (
                            <option key={m.code} value={m.code}>{m.name}</option>
                          ))}
                        </select>
                      </div>
                      <div>
                        <label className="block text-[#6E6E73] mb-1">默认分辨率</label>
                        <select
                          value={config.defaultResolution}
                          onChange={(e) => setConfig({ ...config, defaultResolution: e.target.value })}
                          className="w-full px-3 py-2 rounded-xl bg-[#F5F5F7] border border-black/[0.08]"
                        >
                          {['480P', '720P', '1080P', '4K'].map((r) => (
                            <option key={r} value={r}>{r}</option>
                          ))}
                        </select>
                      </div>
                      <div>
                        <label className="block text-[#6E6E73] mb-1">默认比例</label>
                        <select
                          value={config.defaultRatio}
                          onChange={(e) => setConfig({ ...config, defaultRatio: e.target.value })}
                          className="w-full px-3 py-2 rounded-xl bg-[#F5F5F7] border border-black/[0.08]"
                        >
                          {['9:16', '16:9', '1:1', '4:3', '3:4', '21:9'].map((r) => (
                            <option key={r} value={r}>{r}</option>
                          ))}
                        </select>
                      </div>
                      <div>
                        <label className="block text-[#6E6E73] mb-1">默认时长</label>
                        <select
                          value={config.defaultDuration}
                          onChange={(e) => setConfig({ ...config, defaultDuration: Number(e.target.value) })}
                          className="w-full px-3 py-2 rounded-xl bg-[#F5F5F7] border border-black/[0.08]"
                        >
                          {[5, 10, 15, 20, 25, 30].map((d) => (
                            <option key={d} value={d}>{d} 秒</option>
                          ))}
                        </select>
                      </div>
                    </div>
                  </div>
                )}

                {settingsTab === 'output' && (
                  <div className="space-y-3.5">
                    <div>
                      <label className="block font-medium text-[#1D1D1F] mb-1">视频输出目录</label>
                      <div className="flex gap-2">
                        <input
                          type="text"
                          value={config.outputDir}
                          onChange={(e) => setConfig({ ...config, outputDir: e.target.value })}
                          className="flex-1 px-3 py-1.5 rounded-xl bg-[#F5F5F7] border border-black/[0.08] font-mono"
                        />
                        <button
                          onClick={() => pushToast('已选择输出目录：/Users/studio/Movies/link-video', 'info')}
                          className="px-3 py-1.5 rounded-xl bg-[#F5F5F7] border border-black/[0.08] font-medium"
                        >
                          选择目录…
                        </button>
                      </div>
                    </div>
                    <label className="flex items-center justify-between py-1">
                      <span>按日期分文件夹存放（如 <code className="bg-black/[0.04] px-1 rounded">output/2026-12-02/</code>）</span>
                      <input
                        type="checkbox"
                        checked={config.dateSubdir}
                        onChange={(e) => setConfig({ ...config, dateSubdir: e.target.checked })}
                        className="w-4 h-4 accent-[#007AFF]"
                      />
                    </label>
                    <div>
                      <label className="block font-medium text-[#1D1D1F] mb-1">文件名格式（重名自动追加 _r1 不覆盖）</label>
                      <select
                        value={config.nameFormat}
                        onChange={(e) => setConfig({ ...config, nameFormat: e.target.value })}
                        className="w-full px-3 py-2 rounded-xl bg-[#F5F5F7] border border-black/[0.08]"
                      >
                        <option value="summary_id">提示词摘要_短码（推荐，如 镜头缓慢推进_a3f9c1e2.mp4）</option>
                        <option value="id_only">仅 8 位短码（如 a3f9c1e2.mp4）</option>
                        <option value="custom">自定义模板（支持 {'{date}'} {'{prompt}'} {'{id}'}）</option>
                      </select>
                    </div>
                  </div>
                )}

                {settingsTab === 'queue' && (
                  <div className="space-y-4">
                    <div>
                      <div className="flex justify-between mb-1">
                        <span className="font-medium text-[#1D1D1F]">最大并发数（改完立刻生效）</span>
                        <span className="font-semibold text-[#007AFF] tabular-nums">{config.concurrency} 条</span>
                      </div>
                      <input
                        type="range"
                        min={1}
                        max={10}
                        value={config.concurrency}
                        onChange={(e) => setConfig({ ...config, concurrency: Number(e.target.value) })}
                        className="w-full accent-[#007AFF]"
                      />
                      <div className="flex justify-between text-[11px] text-[#86868B] tabular-nums">
                        <span>1</span><span>默认 2</span><span>10</span>
                      </div>
                    </div>

                    <div>
                      <div className="flex justify-between mb-1">
                        <span className="font-medium text-[#1D1D1F]">网络类错误自动重试次数（入队时固化）</span>
                        <span className="font-semibold text-[#1D1D1F] tabular-nums">{config.maxAttempts} 次</span>
                      </div>
                      <input
                        type="range"
                        min={0}
                        max={10}
                        value={config.maxAttempts}
                        onChange={(e) => setConfig({ ...config, maxAttempts: Number(e.target.value) })}
                        className="w-full accent-[#007AFF]"
                      />
                    </div>
                  </div>
                )}

                {settingsTab === 'ui' && (
                  <div className="space-y-3">
                    {[
                      { key: 'clearEditorAfterQueue', label: '加入待发后清空编辑区提示词' },
                      { key: 'confirmBeforePublish', label: '点击「发布」前弹出二次确认' },
                      { key: 'confirmPresetOverwrite', label: '套用预设覆盖非空编辑区时先确认' },
                      { key: 'notifyOnFinish', label: '整批任务结束时发送系统通知' },
                    ].map((item) => (
                      <label key={item.key} className="flex items-center justify-between py-1.5 border-b border-black/[0.05]">
                        <span>{item.label}</span>
                        <input
                          type="checkbox"
                          checked={config[item.key]}
                          onChange={(e) => setConfig({ ...config, [item.key]: e.target.checked })}
                          className="w-4 h-4 accent-[#007AFF]"
                        />
                      </label>
                    ))}
                  </div>
                )}

                {settingsTab === 'models' && (
                  <div className="space-y-4">
                    <div>
                      <p className="font-medium text-[#1D1D1F] mb-1.5">当前白名单模型（4 个可用）</p>
                      <div className="rounded-xl border border-black/[0.08] divide-y divide-black/[0.05] overflow-hidden">
                        {MODELS.map((m) => (
                          <div key={m.code} className="px-3 py-2 bg-[#FAFAFC] flex items-center justify-between text-[12px]">
                            <div>
                              <span className="font-medium text-[#1D1D1F]">{m.name}</span>
                              <span className="ml-2 font-mono text-[11px] text-[#86868B]">{m.code}</span>
                            </div>
                            <span className="text-emerald-600 text-[11px] font-medium">已启用</span>
                          </div>
                        ))}
                      </div>
                      <p className="mt-1.5 text-[11px] text-[#86868B]">
                        如需增删白名单，请编辑 <code className="bg-black/[0.04] px-1 rounded">data/config.json</code> 的 <code className="bg-black/[0.04] px-1 rounded">models</code> 数组。
                      </p>
                    </div>

                    <div className="pt-2 border-t border-black/[0.06] flex items-center justify-between">
                      <div>
                        <p className="font-medium text-[#1D1D1F]">缩略图磁盘缓存</p>
                        <p className="text-[11px] text-[#86868B] tabular-nums">上限 500 MB / 5000 个（当前占用 18.4 MB）</p>
                      </div>
                      <button
                        onClick={() => pushToast('已清空 data/cache/thumbs/ 缩略图缓存', 'success')}
                        className="px-3 py-1.5 rounded-xl bg-[#F5F5F7] hover:bg-[#E5E5EA] text-[#1D1D1F] font-medium"
                      >
                        清空缩略图缓存
                      </button>
                    </div>
                  </div>
                )}
              </div>

              <div className="px-5 py-3 bg-[#F6F6F8] border-t border-black/[0.07] flex justify-end">
                <button
                  onClick={() => { setActiveModal(null); pushToast('设置已保存', 'success'); }}
                  className="px-4 py-1.5 rounded-xl bg-[#007AFF] text-white text-[12.5px] font-medium shadow-xs"
                >
                  完成
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* 6. Diagnostics Modal (诊断信息 PRD §14) */}
      {activeModal === 'diagnostics' && (
        <div className="fixed inset-0 bg-black/30 backdrop-blur-xs z-50 flex items-center justify-center p-4">
          <div className="w-full max-w-lg bg-white rounded-2xl shadow-2xl border border-black/[0.08] overflow-hidden">
            <div className="px-5 py-3.5 border-b border-black/[0.07] flex items-center justify-between">
              <h3 className="text-[14px] font-semibold text-[#1D1D1F]">系统与队列诊断信息</h3>
              <button onClick={() => setActiveModal(null)} className="text-[#86868B] hover:text-[#1D1D1F]">
                <X className="w-4 h-4" />
              </button>
            </div>
            <div className="p-5">
              <pre className="p-3.5 rounded-xl bg-[#F5F5F7] border border-black/[0.07] text-[11.5px] font-mono text-[#1D1D1F] leading-relaxed overflow-x-auto select-text">
{`link-video 0.1.0 · macOS 15.1 (Apple Silicon) · 运行 3 小时 12 分
API Key: ${config.apiKey ? config.apiKey.slice(0, 7) + '****（有效）' : '未配置'}
本机 HTTP: 127.0.0.1:17864 (Bearer Token 已就绪)
模型目录: 4 个可用，缓存 2 分钟前

队列: ${queueCounts.total} 条 · ${queueCounts.running} 在跑 · ${queueCounts.queued} 排队 · ${queueCounts.finished} 已结束 · 已花约 ${queueCounts.spentTotal} 点

最近错误记录:
  04:12:33  4f8d1c29  上游 500  服务端内部错误（已重试 3 次）
  03:58:01  2d6b8e77  下载失败  CDN 下载连接中断（已重试 3 次）

日志: ~/Library/Application Support/link-video/logs/run.log（2.3 MB）`}
              </pre>
              <div className="mt-4 flex justify-end gap-2">
                <button
                  onClick={() => {
                    pushToast('诊断报告已复制到剪贴板', 'success');
                    setActiveModal(null);
                  }}
                  className="px-4 py-1.5 rounded-xl bg-[#007AFF] text-white text-[12.5px] font-medium inline-flex items-center gap-1.5"
                >
                  <Copy className="w-3.5 h-3.5" />
                  <span>一键复制诊断报告</span>
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* 7. Video Player Lightbox Modal (PRD §15: Space to pause, Esc to close) */}
      {playingTask && (
        <div
          onClick={() => setPlayingTask(null)}
          className="fixed inset-0 bg-black/75 backdrop-blur-xl z-50 flex items-center justify-center p-6"
        >
          <div
            onClick={(e) => e.stopPropagation()}
            className="w-full max-w-2xl bg-[#1C1C1E] text-white rounded-2xl shadow-2xl border border-white/10 overflow-hidden"
          >
            <div className="px-4 py-3 border-b border-white/10 flex items-center justify-between text-[12.5px]">
              <div className="flex items-center gap-2 truncate">
                <span className="font-mono text-white/60">{playingTask.id}</span>
                <span className="truncate font-medium">{playingTask.files?.[0]?.name || 'preview.mp4'}</span>
              </div>
              <button onClick={() => setPlayingTask(null)} className="p-1 rounded-lg hover:bg-white/10 text-white/70 hover:text-white">
                <X className="w-4 h-4" />
              </button>
            </div>

            {/* Simulated Video Canvas */}
            <div
              onClick={() => setIsVideoPlaying((p) => !p)}
              className="aspect-video bg-black relative flex items-center justify-center cursor-pointer overflow-hidden"
            >
              <img
                src={playingTask.images?.[0]?.url}
                alt=""
                className={`w-64 h-64 object-contain transition-transform duration-[4000ms] ease-in-out ${
                  isVideoPlaying ? 'scale-125' : 'scale-100'
                }`}
              />
              <div className="absolute bottom-3 left-4 right-4 flex items-center justify-between text-[11.5px] text-white/80 bg-black/55 backdrop-blur-md px-3 py-2 rounded-xl border border-white/10">
                <div className="flex items-center gap-2.5">
                  <button className="p-1 rounded hover:bg-white/15">
                    {isVideoPlaying ? <Pause className="w-4 h-4" /> : <Play className="w-4 h-4 fill-current" />}
                  </button>
                  <span className="tabular-nums font-mono">{isVideoPlaying ? '00:03 / 00:05' : '已暂停（按 Space 继续）'}</span>
                </div>
                <span className="text-white/60">{playingTask.resolution} · {playingTask.ratio} · {playingTask.duration}s</span>
              </div>
            </div>

            <div className="px-4 py-3 bg-[#242426] flex items-center justify-between text-[12px]">
              <span className="text-white/60 truncate max-w-md">{playingTask.prompt}</span>
              <div className="flex items-center gap-2 shrink-0">
                <button
                  onClick={() => pushToast(`已在访达中打开：${playingTask.files?.[0]?.path}`, 'info')}
                  className="px-3 py-1.5 rounded-lg bg-white/10 hover:bg-white/15 text-white font-medium inline-flex items-center gap-1.5"
                >
                  <FolderOpen className="w-3.5 h-3.5" />
                  <span>打开文件夹</span>
                </button>
              </div>
            </div>
          </div>
        </div>
      )}

      {/* 8. Image Lightbox Preview */}
      {previewImage && (
        <div
          onClick={() => setPreviewImage(null)}
          className="fixed inset-0 bg-black/70 backdrop-blur-md z-50 flex items-center justify-center p-6"
        >
          <div onClick={(e) => e.stopPropagation()} className="bg-white rounded-2xl p-3 shadow-2xl max-w-md w-full">
            <img src={previewImage.url} alt={previewImage.name} className="w-full aspect-square object-cover rounded-xl" />
            <div className="mt-2.5 px-1 flex items-center justify-between text-[12px]">
              <span className="font-medium text-[#1D1D1F]">{previewImage.name}</span>
              <span className="text-[#86868B] tabular-nums">{formatBytes(previewImage.sizeBytes)}</span>
            </div>
          </div>
        </div>
      )}

      {/* =====================================================================
          APPLE NATIVE HUD TOAST STACK
      ====================================================================== */}
      <div className="fixed bottom-4 left-1/2 -translate-x-1/2 z-50 flex flex-col items-center gap-2 pointer-events-none">
        {toasts.map((toast) => (
          <div
            key={toast.id}
            className="px-4 py-2 rounded-full bg-[#1D1D1F]/90 backdrop-blur-xl text-white text-[12px] font-medium shadow-xl border border-white/10 flex items-center gap-2 animate-fade-in"
          >
            {toast.type === 'success' && <CheckCircle2 className="w-3.5 h-3.5 text-emerald-400 shrink-0" />}
            {toast.type === 'error' && <XCircle className="w-3.5 h-3.5 text-red-400 shrink-0" />}
            {toast.type === 'info' && <Info className="w-3.5 h-3.5 text-[#0A84FF] shrink-0" />}
            <span>{toast.message}</span>
          </div>
        ))}
      </div>
    </div>
  );
}