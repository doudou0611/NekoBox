export interface Typography {
  body_font_id: string | null;
  title_font_id: string | null;
  text_scale: number;
  body_weight: number;
  title_weight: number;
}
export const DEFAULT_TYPOGRAPHY: Typography = {
  body_font_id: null,
  title_font_id: null,
  text_scale: 100,
  body_weight: 400,
  title_weight: 500,
};
export interface UserFont {
  id: string;
  name: string;
  family: string;
  filename: string;
  format: string;
  weight: number;
  weight_range: [number, number] | null;
  size_bytes: number;
  imported_at: string;
}
export interface DeleteFontResult {
  fonts: UserFont[];
  typography: Typography;
}
