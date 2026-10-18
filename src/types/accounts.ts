import type { BangumiAccount } from './local';
export type HikarinagiAccount = BangumiAccount;
export interface BeginHikarinagiLogin {
  flow_id: string;
  authorization_url: string;
  expires_in_seconds: number;
}
export interface HikarinagiLoginFlow {
  flow_id: string;
  status: 'pending' | 'completed' | 'failed' | 'cancelled';
  message: string;
  account: HikarinagiAccount | null;
}
export interface VndbSettings {
  has_api_token: boolean;
}
export interface VndbConnection {
  username: string;
  permissions: string[];
}
export interface AccountSyncReport {
  processed: number;
  synced: number;
  skipped: number;
  failed: number;
  failures: { title: string; message: string }[];
  message: string;
}

export interface NextMoeAccount {
  status: 'signed_out' | 'authenticated' | 'offline' | 'expired';
  profile: {
    id: string;
    username: string;
    nickname: string;
    avatar_url: string | null;
  } | null;
  message: string;
}
export interface NextMoeLoginFlow {
  flow_id: string;
  status: 'pending' | 'completed' | 'failed' | 'cancelled';
  message: string;
  account: NextMoeAccount | null;
}
