export interface RelocationRequest {
  install_id: string;
  expected_path: string;
  directory: string;
}
export interface RelocationPreview {
  fingerprint: string;
  items: {
    install_id: string;
    title: string;
    old_path: string;
    new_path: string;
    ready: boolean;
    message: string;
  }[];
}
